// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Thin Microsoft Graph Mail worker adapter over [`buzon_graph`].

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use buzon_cache::Cache;
use buzon_graph::{
    file_found, graph_ask_server_raw, graph_backfill_step_with, graph_body_hits,
    graph_create_folder, graph_delete, graph_delete_attachment, graph_delete_folder,
    graph_fetch_raw, graph_find_text, graph_list_folders, graph_list_ids, graph_list_old_ids,
    graph_load_folder, graph_mark_answered_payload, graph_master_categories, graph_move_folder,
    graph_move_uids, graph_patch_message, graph_post_draft, graph_purge_uids, graph_resolve,
    graph_send_mime, graph_sync_folder, graph_undo_move, BackfillUpdate, GraphFolder, GraphState,
    GRAPH_BACKFILL_BACKOFF,
};
use buzon_mail_io::ids::hash_uid;
use buzon_mail_io::sync::{index_pause, IndexQueue};
use buzon_models::{folder_is_hidden, slashed_name, Folder, FolderHierarchy, FolderKind, Message};
use serde_json::json;
use tokio::sync::mpsc;

use crate::config::{filter_body_needles, load_privacy, AccountConfig};
use crate::datefmt::now as now_unix;
use crate::desktop::power::{reaches_internet, saving_data};
use crate::i18n::{i18n, i18n_f};

use super::auth::fetch_oauth_token;
use super::chores::{auto_empty_due, auto_empty_roles, graph_before_date, role_folder_path};
use super::compose::build::{build_draft, build_email, draft_message_id, restore_msgid_case};
use super::compose::editable::{queued_with_bcc, with_bcc};
use super::drafts::{draft_not_saved, saving_text};
use super::folders::{chip_count_of, restore_folders, snoozed_counts};
use super::headers::label_from_timestamp;
use super::lane::{related_from_cache, thread_summaries_with_members};
use super::offline::{keep as offline_keep, Offline, RECHECK};
use super::outbox::{
    answered_copies, delete_queued, drop_superseded_outbox, due_outbox_items, emit_outbox,
    note_answered, raw_in_reply_to, schedule_send, send_failed,
};
use super::render::attachments::extract_attachments;
use super::render::{body_cacheable, render_raw};
use super::strip::{cache_rewritten, strip_refused};
use super::{MailRequest, OutgoingMessage, ServerFound, ServerSearch, WorkerEvent};

/// Runs the Microsoft Graph Mail worker loop for `account_id`.
pub(super) async fn run_graph(
    account_id: u32,
    account: AccountConfig,
    rx: mpsc::UnboundedReceiver<MailRequest>,
    emit: impl Fn(WorkerEvent),
) {
    let account_for_labels = account.clone();
    let wrapped_emit = move |mut ev: WorkerEvent| {
        if let WorkerEvent::SenderChecked { ref mut check, .. } = ev {
            if let Some(ref mut label) = check.label {
                crate::services::graph_labels::fill(&account_for_labels, label);
            }
        }
        emit(ev);
    };

    let mut worker = GraphWorker {
        account_id,
        account: account.clone(),
        cache: Cache::open()
            .map_err(|e| tracing::warn!("cache unavailable: {e}"))
            .ok(),
        state: GraphState::new(account.folder_roles.clone(), account.hidden_folders.clone()),
        offline: Offline::default(),
        last_auto_empty: None,
        status_up: Cell::new(false),
        emit: wrapped_emit,
    };
    worker.run(rx).await;
}

struct GraphWorker<E: Fn(WorkerEvent)> {
    account_id: u32,
    account: AccountConfig,
    cache: Option<Cache>,
    state: GraphState,
    offline: Offline,
    last_auto_empty: Option<Instant>,
    /// Set while a status line is up, so the request that put it up takes it down.
    status_up: Cell<bool>,
    emit: E,
}

impl<E: Fn(WorkerEvent)> GraphWorker<E> {
    fn emit(&self, ev: WorkerEvent) {
        if let WorkerEvent::Status(ref text) = ev {
            self.status_up.set(!text.is_empty());
        }
        (self.emit)(ev);
    }

    async fn token(&self, quiet: bool) -> Option<String> {
        if !reaches_internet() {
            return None;
        }
        match fetch_oauth_token(&self.account).await {
            Some(tok) => Some(tok),
            None => {
                if !quiet {
                    let email = [("email", self.account.email.as_str())];
                    // Without a GNOME Online Accounts id it is Buzón's own
                    // Microsoft sign-in, renewed in Buzón's settings.
                    let msg = if self.account.goa_id.is_some() {
                        i18n_f(
                            "GNOME Online Accounts could not provide a sign-in token for {email}. Open Settings → Online Accounts and sign in again.",
                            &email,
                        )
                    } else {
                        i18n_f(
                            "Microsoft did not accept the saved sign-in for {email}. Open Buzón's Settings → Mail Accounts and sign in to it again.",
                            &email,
                        )
                    };
                    self.emit(WorkerEvent::net_error(msg));
                }
                None
            }
        }
    }

    fn emit_folders(&self, list: &[GraphFolder]) {
        let folders: Vec<Folder> = list.iter().map(|g| g.folder.clone()).collect();
        if let Some(ref c) = self.cache {
            c.save_folders(self.account_id, &folders);
        }
        self.emit(WorkerEvent::Folders(folders));
        for g in list {
            self.emit(WorkerEvent::FolderUnread {
                folder_id: g.folder.id,
                unread: g.folder.unread,
            });
        }
        for ev in snoozed_counts(list, |g| (&g.folder, g.total)) {
            self.emit(ev);
        }
    }

    fn refresh_folders(&mut self, token: &str) -> Result<Vec<GraphFolder>, String> {
        let all = graph_list_folders(&self.state.base, token, self.account_id, &self.state.roles)?;
        let visible: Vec<GraphFolder> = all
            .into_iter()
            .filter(|g| !folder_is_hidden(&g.folder.path, Some("/"), &self.state.hidden))
            .collect();
        self.state.adopt_folders(&visible, now_unix());
        self.emit_folders(&visible);
        Ok(visible)
    }

    fn refresh_unread(&mut self, token: &str) {
        if let Ok(list) =
            graph_list_folders(&self.state.base, token, self.account_id, &self.state.roles)
        {
            if !list.is_empty() {
                let visible: Vec<GraphFolder> = list
                    .into_iter()
                    .filter(|g| !folder_is_hidden(&g.folder.path, Some("/"), &self.state.hidden))
                    .collect();
                self.state.adopt_folders(&visible, now_unix());
                self.emit_folders(&visible);
            }
        }
    }

    fn ensure_folder(&mut self, token: &str, path: &str) {
        if self.state.folders.contains_key(path) || path.contains('/') {
            return;
        }
        if graph_create_folder(&self.state.base, token, None, path).is_ok() {
            let _ = self.refresh_folders(token);
        }
    }

    fn emit_body_hits(&self, token: &str, path: &str, folder_id: u32, messages: &[Message]) {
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
        let Some((_, inbox_gid)) = self.state.folders.get(path) else {
            return;
        };
        let listed: HashSet<u32> = messages.iter().map(|m| m.uid).collect();
        let hits = graph_body_hits(&self.state.base, token, inbox_gid, &needles, &listed);
        self.emit(WorkerEvent::BodyHits { folder_id, hits });
    }

    fn auto_empty(&mut self, token: &str) {
        if !auto_empty_due(&self.account, &mut self.last_auto_empty) {
            return;
        }
        let mut purged_any = false;
        for (kind, _role, days) in auto_empty_roles(&self.account) {
            let wk = match kind {
                FolderKind::Junk => "junkemail",
                FolderKind::Trash => "deleteditems",
                _ => continue,
            };
            let before = graph_before_date(days);
            let Ok(ids) = graph_list_old_ids(&self.state.base, token, wk, &before) else {
                continue;
            };
            let folder_path = self
                .cache
                .as_ref()
                .map(|c| c.load_folders(self.account_id))
                .and_then(|fs| role_folder_path(&self.account, &fs, kind, _role));
            for gid in ids {
                let url = format!("{}/me/messages/{gid}", self.state.base);
                if graph_delete(token, &url).is_ok() {
                    let uid = hash_uid(&gid);
                    self.state.uids.remove(&uid);
                    if let (Some(ref c), Some(ref p)) = (&self.cache, &folder_path) {
                        c.delete_message(self.account_id, p, uid);
                    }
                    purged_any = true;
                }
            }
        }
        if purged_any {
            self.refresh_unread(token);
        }
    }

    fn poll_inbox(&mut self, token: &str) {
        if self.state.inbox.is_none() {
            let _ = self.refresh_folders(token);
        }
        if let Some((folder_id, path)) = self.state.inbox.clone() {
            if let Ok(messages) = graph_load_folder(
                token,
                self.account_id,
                folder_id,
                &path,
                self.cache.as_ref(),
                &mut self.state,
                now_unix(),
                label_from_timestamp,
            ) {
                self.emit_body_hits(token, &path, folder_id, &messages);
                let unread = chip_count_of(FolderKind::Inbox, &messages);
                self.emit(WorkerEvent::Messages {
                    folder_id,
                    messages,
                });
                self.emit(WorkerEvent::FolderUnread { folder_id, unread });
            }
        }
        self.refresh_unread(token);
    }

    fn deliver_body(&mut self, token: &str, message_id: u32, path: &str, uid: u32) {
        let Some(gid) = graph_resolve(
            token,
            path,
            uid,
            &mut self.state,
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
        match graph_fetch_raw(&self.state.base, token, &gid) {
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

    fn drop_draft_origin(&mut self, token: &str, msg: &OutgoingMessage) {
        let Some(ref origin) = msg.draft_origin else {
            return;
        };
        if origin.account_id != self.account_id {
            return;
        }
        let _ = graph_purge_uids(
            token,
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
                if let Some(ref c) = self.cache {
                    let messages = c.load_messages(self.account_id, &drafts_path, drafts_id);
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

    fn mark_answered(&mut self, token: &str, in_reply_to: &str, forwards: &str) {
        for (path, uid, forwarded) in
            answered_copies(self.cache.as_ref(), self.account_id, in_reply_to, forwards)
        {
            if let Some(gid) = graph_resolve(
                token,
                &path,
                uid,
                &mut self.state,
                now_unix(),
                label_from_timestamp,
            ) {
                let patch = graph_mark_answered_payload(forwarded);
                let _ = graph_patch_message(&self.state.base, token, &gid, &patch);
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

    fn reload_sent(&mut self, token: &str) {
        let sent_info = self.cache.as_ref().and_then(|c| {
            c.load_folders(self.account_id)
                .into_iter()
                .find(|f| f.kind == FolderKind::Sent)
                .map(|f| (f.id, f.path))
        });
        if let Some((fid, path)) = sent_info {
            if let Ok(messages) = graph_load_folder(
                token,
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
    }

    /// An indexing step that could not start: wait, and after three of them
    /// stop the folder saying it is still loading.
    fn backfill_stalled(&mut self) {
        self.state.backfill_wait = Some(Instant::now() + GRAPH_BACKFILL_BACKOFF);
        let Some(job) = self.state.backfill.front_mut() else {
            return;
        };
        job.failures = job.failures.saturating_add(1);
        if job.failures >= 3 && !job.told {
            job.told = true;
            if let Some(&(folder_id, _)) = self.state.folders.get(&job.path) {
                self.emit(WorkerEvent::BackfillDone { folder_id });
            }
        }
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
        let Some(token) = self.token(true).await else {
            self.offline.restore(&path, &[uid]);
            self.offline.rest(GRAPH_BACKFILL_BACKOFF);
            return;
        };
        let Some(gid) = self.state.uids.get(&uid).cloned() else {
            self.offline.not_kept(&path, uid);
            return;
        };
        match graph_fetch_raw(&self.state.base, &token, &gid) {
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

        if let Some(token) = self.token(false).await {
            if let Err(e) = self.refresh_folders(&token) {
                self.emit(WorkerEvent::net_error(i18n_f(
                    "Could not list folders: {e}",
                    &[("e", &e)],
                )));
            }
        }

        let poll_secs = match load_privacy().fetch_interval_secs {
            0 => 120,
            s => s.max(60),
        };
        let mut poll = tokio::time::interval(Duration::from_secs(poll_secs));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        poll.tick().await;

        loop {
            let can_backfill =
                !self.state.backfill.is_empty() && reaches_internet() && !saving_data();
            let can_offline = self.state.backfill.is_empty()
                && reaches_internet()
                && !saving_data()
                && Offline::wanted(&self.account);

            tokio::select! {
                biased;
                req = rx.recv() => {
                    let Some(req) = req else { break };
                    self.serve(req).await;
                }
                _ = poll.tick() => {
                    if reaches_internet() {
                        if let Some(token) = self.token(true).await {
                            self.poll_inbox(&token);
                        }
                    }
                }
                _ = index_pause(self.state.backfill_wait), if can_backfill => {
                    self.state.backfill_wait = None;
                    if let Some(token) = self.token(true).await {
                        let updates = graph_backfill_step_with(
                            &token,
                            self.account_id,
                            self.cache.as_ref(),
                            &mut self.state,
                            label_from_timestamp,
                        );
                        for upd in updates {
                            match upd {
                                BackfillUpdate::Messages { folder_id, messages } => {
                                    self.emit(WorkerEvent::Messages { folder_id, messages });
                                }
                                BackfillUpdate::MessagesAppend { folder_id, messages } => {
                                    self.emit(WorkerEvent::MessagesAppend { folder_id, messages });
                                }
                                BackfillUpdate::BackfillDone { folder_id } => {
                                    self.emit(WorkerEvent::BackfillDone { folder_id });
                                }
                            }
                        }
                    } else {
                        self.backfill_stalled();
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
    async fn serve(&mut self, req: MailRequest) {
        self.handle(req).await;
        if self.status_up.get() {
            self.emit(WorkerEvent::Status(String::new()));
        }
    }

    async fn handle(&mut self, req: MailRequest) {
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
                let Some(token) = self.token(false).await else {
                    self.emit(WorkerEvent::BackfillDone { folder_id });
                    return;
                };
                self.emit(WorkerEvent::Status(i18n("Syncing…")));
                match graph_sync_folder(
                    &token,
                    self.account_id,
                    folder_id,
                    &path,
                    self.cache.as_ref(),
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) {
                    Ok((messages, complete)) => {
                        self.emit_body_hits(&token, &path, folder_id, &messages);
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
                if let Some(token) = self.token(false).await {
                    self.deliver_body(&token, message_id, &path, uid);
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
                    if let Some(token) = self.token(false).await {
                        for (message_id, uid) in missing {
                            self.deliver_body(&token, message_id, &path, uid);
                        }
                    }
                }
            }
            MailRequest::LoadSource { path, uid, .. } => {
                let Some(token) = self.token(false).await else {
                    return;
                };
                let Some(gid) = graph_resolve(
                    &token,
                    &path,
                    uid,
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load source: {e}",
                        &[("e", "the message is no longer on the server")],
                    )));
                    return;
                };
                match graph_fetch_raw(&self.state.base, &token, &gid) {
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
                let Some(token) = self.token(false).await else {
                    return;
                };
                let Some(gid) = graph_resolve(
                    &token,
                    &path,
                    uid,
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    self.emit(WorkerEvent::net_error(i18n_f(
                        "Could not load attachments: {e}",
                        &[("e", "the message is no longer on the server")],
                    )));
                    return;
                };
                match graph_fetch_raw(&self.state.base, &token, &gid) {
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
                token: req_token,
                path,
                uid,
                ..
            } => {
                let raw = match self.token(false).await {
                    Some(tok) => match graph_resolve(
                        &tok,
                        &path,
                        uid,
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Some(gid) => graph_fetch_raw(&self.state.base, &tok, &gid),
                        None => Err(i18n("Could not reach the server")),
                    },
                    None => Err(i18n("Could not reach the server")),
                };
                self.emit(WorkerEvent::RawExported {
                    token: req_token,
                    raw,
                });
            }
            MailRequest::SetSeen { path, uid, seen } => {
                if let Some(ref c) = self.cache {
                    c.set_unread(self.account_id, &path, uid, !seen);
                }
                if let Some(token) = self.token(true).await {
                    if let Some(gid) = graph_resolve(
                        &token,
                        &path,
                        uid,
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let _ = graph_patch_message(
                            &self.state.base,
                            &token,
                            &gid,
                            &json!({ "isRead": seen }),
                        );
                    }
                }
                self.emit(WorkerEvent::SeenSettled { path, uid });
            }
            MailRequest::MarkAllRead { folder_id, path } => {
                let unread_uids: Vec<u32> = self
                    .cache
                    .as_ref()
                    .map(|c| {
                        c.load_messages(self.account_id, &path, folder_id)
                            .into_iter()
                            .filter(|m| m.unread)
                            .map(|m| m.uid)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(token) = self.token(false).await {
                    for uid in unread_uids {
                        if let Some(gid) = graph_resolve(
                            &token,
                            &path,
                            uid,
                            &mut self.state,
                            now_unix(),
                            label_from_timestamp,
                        ) {
                            let _ = graph_patch_message(
                                &self.state.base,
                                &token,
                                &gid,
                                &json!({ "isRead": true }),
                            );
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
                if let Some(token) = self.token(true).await {
                    if let Some(gid) = graph_resolve(
                        &token,
                        &path,
                        uid,
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let status = if flagged { "flagged" } else { "notFlagged" };
                        let _ = graph_patch_message(
                            &self.state.base,
                            &token,
                            &gid,
                            &json!({ "flag": { "flagStatus": status } }),
                        );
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
                let categories: Vec<String> = if let Some(ref c) = self.cache {
                    c.set_keyword(self.account_id, &path, uid, &keyword, add);
                    c.keywords_of(self.account_id, &path, uid)
                } else if add {
                    vec![keyword.clone()]
                } else {
                    Vec::new()
                };
                if let Some(token) = self.token(true).await {
                    if let Some(gid) = graph_resolve(
                        &token,
                        &path,
                        uid,
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        let _ = graph_patch_message(
                            &self.state.base,
                            &token,
                            &gid,
                            &json!({ "categories": categories }),
                        );
                    }
                }
                self.emit(WorkerEvent::TagSettled { path, uid, keyword });
            }
            MailRequest::FindKeywords => {
                let findings = if let Some(token) = self.token(true).await {
                    graph_master_categories(
                        &self.state.base,
                        &token,
                        self.account_id,
                        self.cache.as_ref(),
                    )
                    .unwrap_or_default()
                } else {
                    Vec::new()
                };
                self.emit(WorkerEvent::KeywordsFound(findings));
            }
            MailRequest::RefreshKeywords { .. } => {
                let mut paths = Vec::new();
                if let Some(token) = self.token(true).await {
                    let entries: Vec<(String, u32)> = self
                        .state
                        .folders
                        .iter()
                        .map(|(p, (fid, _))| (p.clone(), *fid))
                        .collect();
                    for (path, fid) in entries {
                        if graph_load_folder(
                            &token,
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
                if let Some(token) = self.token(false).await {
                    self.ensure_folder(&token, &dest);
                    if let Err(e) = graph_move_uids(
                        &token,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        self.cache.as_ref(),
                        &mut self.state,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not move message: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkSpam { path, uid, dest } => {
                if let Some(token) = self.token(false).await {
                    if let Err(e) = graph_move_uids(
                        &token,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        self.cache.as_ref(),
                        &mut self.state,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not mark as spam: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkHam { path, uid, dest } => {
                if let Some(token) = self.token(false).await {
                    if let Err(e) = graph_move_uids(
                        &token,
                        self.account_id,
                        &path,
                        &[uid],
                        &dest,
                        self.cache.as_ref(),
                        &mut self.state,
                    ) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not mark as not spam: {e}",
                            &[("e", &e)],
                        )));
                    }
                }
            }
            MailRequest::MarkHamMany { path, uids, dest } => {
                if let Some(token) = self.token(false).await {
                    self.ensure_folder(&token, &dest);
                    if let Err(e) = graph_move_uids(
                        &token,
                        self.account_id,
                        &path,
                        &uids,
                        &dest,
                        self.cache.as_ref(),
                        &mut self.state,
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
                if let Some(token) = self.token(false).await {
                    if let Err(e) = graph_move_uids(
                        &token,
                        self.account_id,
                        &path,
                        &uids,
                        &dest,
                        self.cache.as_ref(),
                        &mut self.state,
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
                if let Some(token) = self.token(false).await {
                    let _ = graph_purge_uids(
                        &token,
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
                if let Some(token) = self.token(false).await {
                    if !self.state.folders.contains_key(&path) {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not empty the folder: {e}",
                            &[("e", &format!("unknown folder {path}"))],
                        )));
                    }
                    if let Some((_, gfid)) = self.state.folders.get(&path).cloned() {
                        match graph_list_ids(&self.state.base, &token, &gfid) {
                            Ok(ids) => {
                                let uids: Vec<u32> = ids
                                    .into_iter()
                                    .map(|(gid, _)| {
                                        let uid = hash_uid(&gid);
                                        self.state.uids.insert(uid, gid);
                                        uid
                                    })
                                    .collect();
                                if let Err(e) = graph_purge_uids(
                                    &token,
                                    self.account_id,
                                    &path,
                                    &uids,
                                    self.cache.as_ref(),
                                    &mut self.state,
                                    now_unix(),
                                    label_from_timestamp,
                                ) {
                                    self.emit(WorkerEvent::error(i18n_f(
                                        "Could not empty the folder: {e}",
                                        &[("e", &e)],
                                    )));
                                } else {
                                    self.emit(WorkerEvent::Messages {
                                        folder_id,
                                        messages: Vec::new(),
                                    });
                                    self.emit(WorkerEvent::FolderUnread {
                                        folder_id,
                                        unread: 0,
                                    });
                                }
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
                if let Some(token) = self.token(true).await {
                    match graph_undo_move(
                        &token,
                        self.account_id,
                        &path,
                        &dest,
                        &message_ids,
                        None,
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Ok(_) => {
                            if let Ok(messages) = graph_load_folder(
                                &token,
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
                let done = if let Some(token) = self.token(true).await {
                    match graph_undo_move(
                        &token,
                        self.account_id,
                        &path,
                        &dest,
                        &message_ids,
                        Some(&json!({ "isRead": false })),
                        self.cache.as_ref(),
                        &mut self.state,
                        now_unix(),
                        label_from_timestamp,
                    ) {
                        Ok(_) => {
                            if let Ok(messages) = graph_load_folder(
                                &token,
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
                let Some(token) = self.token(false).await else {
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let res = if let Some((parent, leaf)) = path.rsplit_once('/') {
                    match self.state.folders.get(parent).cloned() {
                        Some((_, pid)) => {
                            graph_create_folder(&self.state.base, &token, Some(&pid), leaf)
                        }
                        None => Err(i18n("the folder it goes in is gone")),
                    }
                } else {
                    graph_create_folder(&self.state.base, &token, None, &path)
                };
                match res {
                    Ok(_) => {
                        let _ = self.refresh_folders(&token);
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
                let Some(token) = self.token(false).await else {
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let Some((_, gid)) = self.state.folders.get(&old_path).cloned() else {
                    self.emit(WorkerEvent::error(i18n("unknown folder")));
                    restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                    return;
                };
                let (old_parent, old_leaf) = old_path.rsplit_once('/').unwrap_or(("", &old_path));
                let (new_parent, new_leaf) = new_path.rsplit_once('/').unwrap_or(("", &new_path));
                let destination = if new_parent != old_parent {
                    if new_parent.is_empty() {
                        Some("msgfolderroot".to_string())
                    } else {
                        match self.state.folders.get(new_parent) {
                            Some((_, pid)) => Some(pid.clone()),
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
                let new_name = (new_leaf != old_leaf).then(|| slashed_name(new_leaf));
                match graph_move_folder(
                    &self.state.base,
                    &token,
                    &gid,
                    destination.as_deref(),
                    new_name.as_deref(),
                ) {
                    Ok(_) => {
                        let _ = self.refresh_folders(&token);
                    }
                    Err(e) => {
                        self.emit(WorkerEvent::error(i18n_f(
                            "Could not rename folder: {e}",
                            &[("e", &e)],
                        )));
                        restore_folders(self.cache.as_ref(), self.account_id, &self.emit);
                        let _ = self.refresh_folders(&token);
                    }
                }
            }
            MailRequest::SetHiddenFolders { paths } => {
                self.state.hidden = paths;
                if let Some(token) = self.token(true).await {
                    let _ = self.refresh_folders(&token);
                }
            }
            MailRequest::DeleteFolder { path, .. } => {
                let Some(token) = self.token(false).await else {
                    return;
                };
                let Some((_, gid)) = self.state.folders.get(&path).cloned() else {
                    self.emit(WorkerEvent::error(i18n(
                        "Could not delete folder: unknown folder",
                    )));
                    return;
                };
                match graph_delete_folder(&self.state.base, &token, &gid) {
                    Ok(()) => {
                        let _ = self.refresh_folders(&token);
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
                let Some(token) = self.token(false).await else {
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
                let Some(gid) = graph_resolve(
                    &token,
                    &path,
                    uid,
                    &mut self.state,
                    now_unix(),
                    label_from_timestamp,
                ) else {
                    strip_refused(
                        &self.emit,
                        i18n("Could not reach the server"),
                        message_id,
                        name,
                        size,
                    );
                    return;
                };
                match graph_delete_attachment(&self.state.base, &token, &gid, &name, size as usize)
                {
                    Ok(()) => {
                        if let Some(ref c) = self.cache {
                            c.delete_body(self.account_id, &path, uid);
                            if let Ok(raw) = graph_fetch_raw(&self.state.base, &token, &gid) {
                                cache_rewritten(c, self.account_id, &path, uid, &raw);
                            } else {
                                c.save_attachments(self.account_id, &path, uid, &[]);
                                c.save_attachment_meta(self.account_id, &path, uid, &[]);
                            }
                        }
                        self.emit(WorkerEvent::AttachmentDeleted {
                            message_id,
                            path,
                            uid,
                            new_uid: Some(uid),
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
                let Some(token) = self.token(false).await else {
                    draft_not_saved(
                        autosave,
                        template,
                        i18n("Could not reach the server"),
                        *message,
                        &self.emit,
                    );
                    return;
                };
                // An autosave is silent.
                if autosave.is_none() {
                    self.emit(WorkerEvent::Status(saving_text(template)));
                }
                let mut folder_id = folder_id;
                let move_dest = if template {
                    self.ensure_folder(&token, &path);
                    match self.state.folders.get(&path) {
                        Some((id, gid)) => {
                            folder_id = *id;
                            Some(gid.clone())
                        }
                        None => {
                            draft_not_saved(
                                autosave,
                                template,
                                i18n("unknown folder"),
                                *message,
                                &self.emit,
                            );
                            return;
                        }
                    }
                } else {
                    None
                };
                let raw = with_bcc(&email.formatted(), &message.bcc);
                match graph_post_draft(&self.state.base, &token, &raw, move_dest.as_deref()) {
                    Ok(_) => {
                        self.drop_draft_origin(&token, &message);
                        if let Ok(messages) = graph_load_folder(
                            &token,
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
                        if let Some(token) = self.token(true).await {
                            self.drop_draft_origin(&token, &message);
                        }
                        return;
                    }
                }
                restore_msgid_case(self.cache.as_ref(), &mut message);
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
                let raw = with_bcc(&email.formatted(), &message.bcc);
                self.emit(WorkerEvent::Status(i18n("Sending…")));
                let Some(token) = self.token(false).await else {
                    send_failed(
                        self.cache.as_ref(),
                        self.account_id,
                        &self.account,
                        &message,
                        sent_path.as_deref(),
                        &if reaches_internet() {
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
                match graph_send_mime(&self.state.base, &token, &raw) {
                    Ok(()) => {
                        self.mark_answered(&token, &message.in_reply_to, &message.forwards);
                        self.drop_draft_origin(&token, &message);
                        drop_superseded_outbox(
                            self.cache.as_ref(),
                            self.account_id,
                            &message,
                            &self.emit,
                        );
                        self.reload_sent(&token);
                        self.emit(WorkerEvent::Sent);
                        self.emit(WorkerEvent::SendDone { ticket, sent: true });
                    }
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
                let Some(token) = self.token(false).await else {
                    return;
                };
                self.emit(WorkerEvent::Status(i18n("Sending…")));
                let mut sent_any = false;
                for item in items {
                    let raw = queued_with_bcc(&item.raw, &item.rcpts);
                    match graph_send_mime(&self.state.base, &token, &raw) {
                        Ok(()) => {
                            let reply_id = raw_in_reply_to(&item.raw);
                            self.mark_answered(&token, &reply_id, &item.forwards);
                            if let Some(ref c) = self.cache {
                                c.delete_outbox(item.id);
                            }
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
                            break;
                        }
                    }
                }
                if sent_any {
                    self.reload_sent(&token);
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
            MailRequest::RefreshUnread | MailRequest::Reconnect => {
                if let Some(token) = self.token(true).await {
                    self.refresh_unread(&token);
                    self.auto_empty(&token);
                }
            }
            MailRequest::FindText { gen, terms, paths } => {
                let mut hits = Vec::new();
                if let Some(token) = self.token(true).await {
                    if let Ok(raw_hits) =
                        graph_find_text(&self.state.base, &token, &terms, &paths, &self.state)
                    {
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
            MailRequest::ImportRaw { token, .. } => {
                self.emit(WorkerEvent::RawImported {
                    token,
                    result: Err(i18n(
                        "A Microsoft account can't receive mail from another account",
                    )),
                });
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
            MailRequest::Locate { message_id } => {
                self.emit(WorkerEvent::Located {
                    message_id,
                    hit: None,
                });
            }
            MailRequest::Quota => {
                self.emit(WorkerEvent::Quota(None));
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
        let Some(token) = self.token(true).await else {
            ask.refuse(self.account_id, "the server cannot be reached right now");
            return;
        };
        match graph_ask_server_raw(&self.state.base, &token, &ask.terms) {
            Ok(items) => {
                let filed = file_found(
                    &items,
                    self.account_id,
                    &ask.paths,
                    ask.keep,
                    &self.state.folders,
                    &mut self.state.uids,
                    self.cache.as_ref(),
                    label_from_timestamp,
                );
                let _ = ask.answer.send(ServerFound {
                    account_id: self.account_id,
                    hits: filed.hits,
                    found: filed.found,
                    trouble: None,
                    done: true,
                });
            }
            Err(_) => {
                ask.refuse(self.account_id, "the server did not answer the search");
            }
        }
    }
}
