// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Background Maildir/mbox import driver over [`buzon_mail_io::local::import`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use buzon_mail_io::local::import::{
    message_id_of, plan_maildir, plan_mbox, plan_source, read_item, ImportItem,
};

use super::LocalWorker;
use crate::i18n::i18n_f;
use crate::worker::WorkerEvent;

const BATCH: usize = 50;

#[derive(Default)]
pub(super) struct Import {
    queue: VecDeque<ImportItem>,
    total: usize,
    done: usize,
    known: HashMap<String, HashSet<String>>,
    dests: Vec<String>,
}

impl Import {
    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

impl<E: Fn(WorkerEvent)> LocalWorker<E> {
    pub(super) fn on_import(&mut self, sources: Vec<PathBuf>, mbox: bool) {
        let root = self.store.root().to_path_buf();
        let mut planned = Vec::new();
        for source in sources {
            let res = if mbox {
                plan_mbox(&source)
            } else if source.is_dir() {
                plan_source(&source, &root).or_else(|_| plan_maildir(&source))
            } else {
                plan_source(&source, &root)
            };
            match res {
                Ok(items) => planned.extend(items),
                Err(err) => {
                    tracing::warn!("import plan failed for {}: {err}", source.display());
                    (self.emit)(WorkerEvent::error(format!("{}: {err}", source.display())));
                }
            }
        }
        if planned.is_empty() {
            return;
        }
        self.import.total += planned.len();
        self.import.queue.extend(planned);
    }

    pub(super) fn import_step(&mut self) {
        if self.import.queue.is_empty() {
            return;
        }
        self.store.hold_uid_files(true);
        for _ in 0..BATCH {
            let Some(item) = self.import.queue.pop_front() else {
                break;
            };
            self.import.done += 1;
            let Ok(Some((raw, flags, keywords))) = read_item(&item) else {
                continue;
            };

            let known = self
                .import
                .known
                .entry(item.dest.clone())
                .or_insert_with(|| {
                    let mut ids = HashSet::new();
                    if self.store.has_folder(&item.dest) {
                        if let Ok(entries) = self.store.scan(&item.dest) {
                            for entry in entries {
                                if let Ok(bytes) = self.store.read(&item.dest, entry.uid) {
                                    if let Some(mid) = message_id_of(&bytes) {
                                        ids.insert(mid);
                                    }
                                }
                            }
                        }
                    }
                    ids
                });

            if let Some(mid) = message_id_of(&raw) {
                if !known.insert(mid) {
                    continue;
                }
            }

            if self
                .store
                .deliver(&item.dest, &raw, &flags, &keywords)
                .is_ok()
                && !self.import.dests.contains(&item.dest)
            {
                self.import.dests.push(item.dest);
            }
        }
        self.store.hold_uid_files(false);

        if self.import.queue.is_empty() {
            (self.emit)(WorkerEvent::Status(String::new()));
            let dests = std::mem::take(&mut self.import.dests);
            self.import = Import::default();
            self.refresh_folders();
            for dest in dests {
                if !self.unread_folders.contains(&dest) {
                    self.unread_folders.push(dest);
                }
            }
        } else {
            (self.emit)(WorkerEvent::Status(i18n_f(
                "Importing {done} of {total} messages…",
                &[
                    ("done", &self.import.done.to_string()),
                    ("total", &self.import.total.to_string()),
                ],
            )));
        }
    }
}
