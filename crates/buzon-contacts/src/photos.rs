// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Lazy background contact-photo index with 30-second filesystem fingerprint polling.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use rusqlite::params;

use crate::local;
use crate::read::{discover_eds_book_dbs, open_book_db, EdsLayout};
use crate::vcard::vcard_photo_with;

const PHOTO_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
enum PhotoLocation {
    Local {
        uid: String,
    },
    Eds {
        db_path: PathBuf,
        layout: EdsLayout,
        uid: String,
    },
}

type Fingerprint = Vec<(PathBuf, u64, u128)>;
type Callback = Arc<dyn Fn() + Send + Sync>;
type ActiveBooksProvider = Arc<dyn Fn() -> (Option<HashMap<String, String>>, bool) + Send + Sync>;

struct IndexState {
    generation: u64,
    ready: bool,
    fingerprint: Fingerprint,
    by_email: HashMap<String, Vec<PhotoLocation>>,
    callbacks: Vec<Callback>,
    provider: Option<ActiveBooksProvider>,
}

struct PhotoIndex {
    state: Arc<Mutex<IndexState>>,
    loader_started: OnceLock<()>,
    watcher_started: OnceLock<()>,
}

static INDEX: OnceLock<PhotoIndex> = OnceLock::new();

fn index() -> &'static PhotoIndex {
    INDEX.get_or_init(|| PhotoIndex {
        state: Arc::new(Mutex::new(IndexState {
            generation: 1,
            ready: false,
            fingerprint: Vec::new(),
            by_email: HashMap::new(),
            callbacks: Vec::new(),
            provider: None,
        })),
        loader_started: OnceLock::new(),
        watcher_started: OnceLock::new(),
    })
}

/// Configures the provider callback returning `(active_eds_books, buzon_local_enabled)`.
pub fn set_books_provider<F>(provider: F)
where
    F: Fn() -> (Option<HashMap<String, String>>, bool) + Send + Sync + 'static,
{
    let mut state = index().state.lock().unwrap_or_else(|e| e.into_inner());
    state.provider = Some(Arc::new(provider));
}

fn current_provider() -> Option<ActiveBooksProvider> {
    let state = index().state.lock().unwrap_or_else(|e| e.into_inner());
    state.provider.clone()
}

fn file_entry(path: &Path) -> Option<(PathBuf, u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((path.to_path_buf(), meta.len(), mtime))
}

fn db_with_siblings(path: &Path) -> [PathBuf; 3] {
    let mut journal = path.as_os_str().to_os_string();
    journal.push("-journal");
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    [
        path.to_path_buf(),
        PathBuf::from(journal),
        PathBuf::from(wal),
    ]
}

fn compute_fingerprint(eds_dbs: &[(String, PathBuf, EdsLayout)]) -> Fingerprint {
    let mut fp = Vec::new();
    for (_, db_path, _) in eds_dbs {
        for p in db_with_siblings(db_path) {
            if let Some(entry) = file_entry(&p) {
                fp.push(entry);
            }
        }
    }
    for p in local::db_paths() {
        if let Some(entry) = file_entry(&p) {
            fp.push(entry);
        }
    }
    fp.sort();
    fp
}

fn build_photo_index(
    active: Option<&HashMap<String, String>>,
    buzon_enabled: bool,
    eds_dbs: &[(String, PathBuf, EdsLayout)],
) -> HashMap<String, Vec<PhotoLocation>> {
    let mut map: HashMap<String, Vec<PhotoLocation>> = HashMap::new();

    for (book_uid, db_path, layout) in eds_dbs {
        if let Some(active_map) = active {
            if !active_map.contains_key(book_uid) {
                continue;
            }
        }
        let Ok(conn) = open_book_db(db_path) else {
            continue;
        };
        let sql = format!(
            "SELECT e.value, c.{} FROM {} c JOIN {} e ON c.{} = e.uid WHERE c.{} LIKE '%PHOTO%'",
            layout.uid_col,
            layout.cards_table,
            layout.emails_table,
            layout.uid_col,
            layout.vcard_col
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            continue;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        }) else {
            continue;
        };
        for (email, uid) in rows.flatten() {
            let key = email.trim().to_lowercase();
            if key.is_empty() {
                continue;
            }
            map.entry(key).or_default().push(PhotoLocation::Eds {
                db_path: db_path.clone(),
                layout: *layout,
                uid,
            });
        }
    }

    if buzon_enabled {
        for (email_lower, uid) in local::photo_entries() {
            if email_lower.is_empty() {
                continue;
            }
            map.entry(email_lower)
                .or_default()
                .push(PhotoLocation::Local { uid });
        }
    }

    map
}

fn load_stable_photo_index() -> (Fingerprint, HashMap<String, Vec<PhotoLocation>>) {
    let (active, buzon_enabled) = current_provider().map(|p| p()).unwrap_or((None, true));
    let mut last = (Vec::new(), HashMap::new());
    for _ in 0..3 {
        let eds_dbs = discover_eds_book_dbs();
        let before = compute_fingerprint(&eds_dbs);
        let map = build_photo_index(active.as_ref(), buzon_enabled, &eds_dbs);
        let after = compute_fingerprint(&discover_eds_book_dbs());
        last = (after.clone(), map);
        if before == after {
            break;
        }
    }
    last
}

fn notify_callbacks(callbacks: Vec<Callback>) {
    for cb in callbacks {
        cb();
    }
}

fn ensure_started() {
    let idx = index();
    idx.loader_started.get_or_init(|| {
        let state = Arc::clone(&idx.state);
        let _ = std::thread::Builder::new()
            .name("eds-photo-load".into())
            .spawn(move || {
                let (fp, map) = load_stable_photo_index();
                let callbacks = {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.fingerprint = fp;
                    guard.by_email = map;
                    guard.ready = true;
                    guard.generation = guard.generation.wrapping_add(1).max(1);
                    guard.callbacks.clone()
                };
                notify_callbacks(callbacks);
            });
    });

    idx.watcher_started.get_or_init(|| {
        let state = Arc::clone(&idx.state);
        let _ = std::thread::Builder::new()
            .name("eds-photo-watch".into())
            .spawn(move || loop {
                std::thread::sleep(PHOTO_REFRESH_INTERVAL);
                let current_fp = compute_fingerprint(&discover_eds_book_dbs());
                let changed = {
                    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.fingerprint != current_fp
                };
                if !changed {
                    continue;
                }
                let (fp, map) = load_stable_photo_index();
                let callbacks = {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.fingerprint = fp;
                    guard.by_email = map;
                    guard.ready = true;
                    guard.generation = guard.generation.wrapping_add(1).max(1);
                    guard.callbacks.clone()
                };
                notify_callbacks(callbacks);
            });
    });
}

/// Registers a callback invoked whenever the contact-photo index updates.
pub fn watch_photo_changes<F>(cb: F)
where
    F: Fn() + Send + Sync + 'static,
{
    {
        let mut guard = index().state.lock().unwrap_or_else(|e| e.into_inner());
        guard.callbacks.push(Arc::new(cb));
    }
    ensure_started();
}

/// Returns the current photo-index generation counter (always >= 1).
pub fn photo_generation() -> u64 {
    ensure_started();
    index()
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .generation
}

/// Returns `true` once the initial background photo scan has completed.
pub fn photos_ready() -> bool {
    ensure_started();
    index()
        .state
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ready
}

/// Triggers an immediate background reload of the photo index after local address-book edits.
pub fn local_changed() {
    ensure_started();
    let state = Arc::clone(&index().state);
    let _ = std::thread::Builder::new()
        .name("local-photo-reload".into())
        .spawn(move || {
            let (fp, map) = load_stable_photo_index();
            let callbacks = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.fingerprint = fp;
                guard.by_email = map;
                guard.ready = true;
                guard.generation = guard.generation.wrapping_add(1).max(1);
                guard.callbacks.clone()
            };
            notify_callbacks(callbacks);
        });
}

/// Loads all decoded contact photos matching `email` (case-insensitive).
pub fn contact_photos(email: &str) -> Vec<Arc<[u8]>> {
    ensure_started();
    let key = email.trim().to_lowercase();
    if key.is_empty() {
        return Vec::new();
    }
    let locations = {
        let guard = index().state.lock().unwrap_or_else(|e| e.into_inner());
        guard.by_email.get(&key).cloned().unwrap_or_default()
    };
    let mut photos = Vec::new();
    for loc in locations {
        match loc {
            PhotoLocation::Local { uid } => {
                if let Some(vcard) = local::vcard_by_uid(&uid) {
                    if let Some(bytes) = vcard_photo_with(&vcard, false) {
                        photos.push(Arc::from(bytes));
                    }
                }
            }
            PhotoLocation::Eds {
                db_path,
                layout,
                uid,
            } => {
                if let Ok(conn) = open_book_db(&db_path) {
                    let sql = format!(
                        "SELECT {} FROM {} WHERE {} = ?1",
                        layout.vcard_col, layout.cards_table, layout.uid_col
                    );
                    if let Ok(vcard) = conn.query_row(&sql, params![uid], |r| r.get::<_, String>(0))
                    {
                        if let Some(bytes) = vcard_photo_with(&vcard, true) {
                            photos.push(Arc::from(bytes));
                        }
                    }
                }
            }
        }
    }
    photos
}
