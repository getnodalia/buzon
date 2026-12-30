// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Pure-Rust configuration types, TOML persistence, filter matching, smart folders,
//! and settings bundle serialization for Buzón.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use serde::de::DeserializeOwned;
use serde::Serialize;

pub mod accounts;
pub mod assistant;
pub mod bundle;
pub mod filters;
pub mod focus;
pub mod forwarded;
pub mod launch_files;
pub mod look;
pub mod prefs;
pub mod privacy;
pub mod remembered;
pub mod sections;
pub mod smart_folders;
pub mod snoozed;
pub mod sound;
pub mod state;
pub mod tags;
pub mod toolbar;
pub mod window;

/// Mailbox folder role used by sidebar section, smart folder, and assistant rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderKind {
    Inbox,
    Starred,
    Sent,
    Drafts,
    Templates,
    Snoozed,
    Archive,
    Junk,
    Trash,
    Custom,
}

impl FolderKind {
    /// Symbolic icon name representing this folder role.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Inbox => "mail-inbox-symbolic",
            Self::Starred => "starred-symbolic",
            Self::Sent => "mail-send-symbolic",
            Self::Drafts => "document-edit-symbolic",
            Self::Templates => "folder-templates-symbolic",
            Self::Snoozed => "alarm-symbolic",
            Self::Archive => "mail-archive-symbolic",
            Self::Junk => "mail-mark-junk-symbolic",
            Self::Trash => "user-trash-symbolic",
            Self::Custom => "folder-symbolic",
        }
    }
}

static TEMP_SERIAL: AtomicU32 = AtomicU32::new(0);
static STABLE_FLATPAK_DATA: OnceLock<bool> = OnceLock::new();

fn stable_data_present() -> bool {
    *STABLE_FLATPAK_DATA.get_or_init(|| {
        dirs::home_dir()
            .map(|h| h.join(".var/app/dev.danielmiguelt.Buzon").is_dir())
            .unwrap_or(false)
    })
}

fn shared_base(own: fn() -> Option<PathBuf>, sub: &str) -> Option<PathBuf> {
    if cfg!(feature = "beta")
        && std::env::var("FLATPAK_ID").as_deref() == Ok("dev.danielmiguelt.Buzon.Beta")
        && stable_data_present()
    {
        return Some(
            dirs::home_dir()?
                .join(".var/app/dev.danielmiguelt.Buzon")
                .join(sub),
        );
    }
    own()
}

/// Base configuration directory (`~/.config`, or stable Flatpak dir under beta feature).
pub fn config_base() -> Option<PathBuf> {
    shared_base(dirs::config_dir, "config")
}

/// Base cache directory (`~/.cache`, or stable Flatpak dir under beta feature).
pub fn cache_base() -> Option<PathBuf> {
    shared_base(dirs::cache_dir, "cache")
}

/// Base data directory (`~/.local/share`, or stable Flatpak dir under beta feature).
pub fn data_base() -> Option<PathBuf> {
    shared_base(dirs::data_dir, "data")
}

/// Path to `name` inside Buzón's configuration directory.
pub fn config_file(name: &str) -> Option<PathBuf> {
    Some(config_base()?.join("buzon").join(name))
}

/// Write UTF-8 text to `path` with mode `0600` on Unix.
pub fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    write_private_bytes(path, contents.as_bytes())
}

/// Alias for [`write_private`].
pub fn write_private_file(path: &Path, contents: &str) -> io::Result<()> {
    write_private(path, contents)
}

/// Write raw bytes to `path` with mode `0600` on Unix, tightening pre-existing files first.
pub fn write_private_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    file.write_all(contents)
}

/// Create `dir` recursively with mode `0700` on Unix, tightening group/other bits if set.
pub fn private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let mode = fs::metadata(dir)?.permissions().mode();
        if mode & 0o077 != 0 {
            if let Err(err) = fs::set_permissions(dir, fs::Permissions::from_mode(0o700)) {
                tracing::warn!("could not tighten permissions on {}: {err}", dir.display());
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

/// Atomically replace `path` (following symlinks) by writing to a sibling temp file and renaming.
pub fn replace_file(path: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let pid = std::process::id();
    let serial = TEMP_SERIAL.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_file_name(format!(".{name}.{pid}-{serial}.tmp"));
    let result = write(&tmp).and_then(|()| fs::rename(&tmp, &target));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Read and parse a TOML file, returning `None` on missing path, read failure, or parse error.
pub fn read_toml<T: DeserializeOwned>(path: Option<PathBuf>) -> Option<T> {
    let path = path?;
    let text = fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

/// Serialize `value` as pretty TOML and atomically write it with `0600` permissions.
pub fn save_private_toml<T: Serialize>(
    path: Option<PathBuf>,
    value: &T,
    what: &str,
    make_dir: bool,
) {
    let Some(path) = path else {
        return;
    };
    if make_dir {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
    }
    match toml::to_string_pretty(value) {
        Ok(text) => {
            if let Err(err) = replace_file(&path, |tmp| write_private(tmp, &text)) {
                tracing::warn!("could not save {what}: {err}");
            }
        }
        Err(err) => {
            tracing::warn!("could not serialize {what}: {err}");
        }
    }
}

/// Serialize `value` as pretty TOML and atomically write it with default permissions.
pub fn save_plain_toml<T: Serialize>(path: Option<PathBuf>, value: &T) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = toml::to_string_pretty(value) {
        let _ = replace_file(&path, |tmp| fs::write(tmp, &text));
    }
}

/// Serde predicate: true when `*b == false`.
pub fn is_false(b: &bool) -> bool {
    !*b
}

/// Serde default function returning `true`.
pub fn default_on() -> bool {
    true
}

/// Serde predicate: true when `*v == 0`.
pub fn is_zero(v: &u32) -> bool {
    *v == 0
}

/// Serde predicate: true when `*b == true`.
pub fn is_true(b: &bool) -> bool {
    *b
}
