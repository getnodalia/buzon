// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! New-mail notification sound configuration (`sound.toml`) and custom audio storage.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{config_file, data_base, read_toml, save_plain_toml};

/// Built-in notification sound names.
pub const BUILTIN_SOUNDS: [&str; 4] = ["click", "hum", "string", "swing"];

/// Sentinel sound identifier for a user-imported custom sound file.
pub const CUSTOM_SOUND: &str = "custom";

/// Resolved playback source for a new-mail sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SoundSource {
    Resource(String),
    File(PathBuf),
}

/// Persisted new-mail sound settings (`sound.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewMailSound {
    pub enabled: bool,
    pub sound: String,
    #[serde(default)]
    pub when_focused: bool,
}

fn sound_path() -> Option<PathBuf> {
    config_file("sound.toml")
}

fn custom_sound_dir() -> Option<PathBuf> {
    data_base().map(|d| d.join("buzon").join("notification-sound"))
}

/// Strip leading ID3v2 tags (including optional 10-byte footers) from audio bytes.
pub fn without_id3v2(mut bytes: &[u8]) -> &[u8] {
    while bytes.len() >= 10 && &bytes[..3] == b"ID3" && bytes[6..10].iter().all(|&b| b & 0x80 == 0)
    {
        let size = (usize::from(bytes[6]) << 21)
            | (usize::from(bytes[7]) << 14)
            | (usize::from(bytes[8]) << 7)
            | usize::from(bytes[9]);
        let footer = if bytes[5] & 0x10 != 0 { 10 } else { 0 };
        let total = 10 + size + footer;
        if total > bytes.len() {
            break;
        }
        bytes = &bytes[total..];
    }
    bytes
}

/// Locate the user's currently stored custom sound file, if any.
pub fn custom_sound() -> Option<PathBuf> {
    let dir = custom_sound_dir()?;
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with('.'));
        if !hidden && path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Copy `src` into the custom sound directory, stripping any leading ID3v2 tags.
pub fn set_custom_sound(src: &Path) -> io::Result<PathBuf> {
    let dir = custom_sound_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no data directory"))?;
    let file_name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file"))?;
    fs::create_dir_all(&dir)?;
    let bytes = fs::read(src)?;
    let stripped = without_id3v2(&bytes);
    let incoming = dir.join(".incoming");
    fs::write(&incoming, stripped)?;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.file_name() != ".incoming" {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let dest = dir.join(file_name);
    fs::rename(&incoming, &dest)?;
    Ok(dest)
}

impl NewMailSound {
    /// Resolve this configuration to a resource URI or custom file path.
    pub fn source(&self) -> Option<SoundSource> {
        if self.sound == CUSTOM_SOUND {
            let path = custom_sound()?;
            if let Ok(bytes) = fs::read(&path) {
                if bytes.starts_with(b"ID3") {
                    let clean = without_id3v2(&bytes);
                    if clean.len() < bytes.len() {
                        if let Some(dir) = path.parent() {
                            let tmp = dir.join(".incoming");
                            match fs::write(&tmp, clean).and_then(|()| fs::rename(&tmp, &path)) {
                                Ok(()) => {
                                    tracing::info!(
                                        "stripped ID3v2 header from custom sound {}",
                                        path.display()
                                    );
                                }
                                Err(err) => {
                                    let _ = fs::remove_file(&tmp);
                                    tracing::warn!(
                                        "could not strip ID3v2 header from {}: {err}",
                                        path.display()
                                    );
                                }
                            }
                        }
                    }
                }
            }
            return Some(SoundSource::File(path));
        }

        let name = BUILTIN_SOUNDS
            .iter()
            .copied()
            .find(|&s| s == self.sound)
            .unwrap_or(BUILTIN_SOUNDS[0]);
        Some(SoundSource::Resource(format!(
            "/dev/danielmiguelt/Buzon/sounds/{name}.ogg"
        )))
    }
}

/// Load `sound.toml`, inferring defaults from any existing custom sound file if absent.
pub fn load_new_mail_sound() -> NewMailSound {
    if let Some(saved) = read_toml::<NewMailSound>(sound_path()) {
        return saved;
    }
    let has_custom = custom_sound().is_some();
    NewMailSound {
        enabled: has_custom,
        sound: if has_custom {
            CUSTOM_SOUND.to_owned()
        } else {
            BUILTIN_SOUNDS[0].to_owned()
        },
        when_focused: false,
    }
}

/// Save `sound.toml`.
pub fn save_new_mail_sound(sound: &NewMailSound) {
    save_plain_toml(sound_path(), sound);
}

/// Resolve the active new-mail sound source, or `None` if disabled.
pub fn new_mail_sound() -> Option<SoundSource> {
    let sound = load_new_mail_sound();
    if sound.enabled {
        sound.source()
    } else {
        None
    }
}

/// True when the new-mail sound is enabled and configured to play while focused.
pub fn sound_when_focused() -> bool {
    let sound = load_new_mail_sound();
    sound.enabled && sound.when_focused
}
