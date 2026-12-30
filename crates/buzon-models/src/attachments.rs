// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Attachment metadata, file-type classification, image sniffing, and gallery sort order.

/// Downloaded attachment bytes with a filename.
#[derive(Debug, Clone)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
}

const IMAGE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "heic", "heif", "avif",
];

/// Lowercased ASCII alphanumeric file extension up to 8 characters, or empty when absent/invalid.
pub fn ext_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, ext))
            if !ext.is_empty()
                && ext.len() <= 8
                && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            ext.to_ascii_lowercase()
        }
        _ => String::new(),
    }
}

/// True when `name` has a common raster image filename extension.
pub fn is_image_name(name: &str) -> bool {
    let ext = ext_of(name);
    !ext.is_empty() && IMAGE_EXTENSIONS.contains(&ext.as_str())
}

/// Searchable English type keywords stored alongside attachment metadata.
pub fn type_keywords(name: &str) -> &'static str {
    match ext_of(name).as_str() {
        "pdf" => "pdf document",
        "doc" | "docx" | "odt" | "rtf" => "word document",
        "xls" | "xlsx" | "ods" | "csv" => "excel spreadsheet",
        "ppt" | "pptx" | "odp" => "powerpoint presentation slides",
        "zip" | "gz" | "tar" | "7z" | "rar" | "xz" | "bz2" => "archive compressed",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "audio music sound",
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => "video movie",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "ico" => {
            "image photo picture"
        }
        "ics" => "calendar event",
        "txt" | "md" => "text document",
        _ => "file",
    }
}

/// Numeric attachment category pinned to `attachment_meta.bucket` on disk.
pub fn type_bucket(name: &str) -> u32 {
    match ext_of(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "ico" => 1,
        "pdf" => 2,
        "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt"
        | "pptx" | "odp" | "ics" => 3,
        "zip" | "gz" | "tar" | "7z" | "rar" | "xz" | "bz2" => 4,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "mp4" | "mov" | "mkv" | "webm" | "avi"
        | "m4v" => 5,
        _ => 6,
    }
}

/// Sniffs common image magic bytes, falling back to `"jpg"`.
pub fn image_ext(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG") {
        "png"
    } else if data.starts_with(b"GIF8") {
        "gif"
    } else if data.starts_with(b"BM") {
        "bmp"
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        "webp"
    } else {
        "jpg"
    }
}

/// Attachments gallery sort order. Variant indices are persisted in `state.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GallerySort {
    #[default]
    Newest,
    Oldest,
    Name,
    NameDesc,
    Sender,
    SenderDesc,
    Largest,
    Smallest,
    Type,
    TypeDesc,
}

impl GallerySort {
    /// Decodes a persisted gallery sort index, defaulting to `Newest`.
    pub fn from_index(index: u32) -> Self {
        match index {
            0 => Self::Newest,
            1 => Self::Oldest,
            2 => Self::Name,
            3 => Self::NameDesc,
            4 => Self::Sender,
            5 => Self::SenderDesc,
            6 => Self::Largest,
            7 => Self::Smallest,
            8 => Self::Type,
            9 => Self::TypeDesc,
            _ => Self::Newest,
        }
    }

    /// Stable numeric index persisted in `state.toml`.
    pub fn index(self) -> u32 {
        match self {
            Self::Newest => 0,
            Self::Oldest => 1,
            Self::Name => 2,
            Self::NameDesc => 3,
            Self::Sender => 4,
            Self::SenderDesc => 5,
            Self::Largest => 6,
            Self::Smallest => 7,
            Self::Type => 8,
            Self::TypeDesc => 9,
        }
    }
}

/// Attachment metadata scanned from message headers/BODYSTRUCTURE prior to download.
#[derive(Debug, Clone)]
pub struct AttachmentMeta {
    pub idx: u32,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub section: String,
}

/// Attachment entry rendered in the Attachments Gallery.
#[derive(Debug, Clone)]
pub struct GalleryItem {
    pub account_id: u32,
    pub folder_path: String,
    pub folder_name: String,
    pub uid: u32,
    pub name: String,
    pub size: u64,
    pub downloaded: bool,
    pub from_name: String,
    pub subject: String,
    pub timestamp: i64,
    pub data: Option<Vec<u8>>,
}

impl GalleryItem {
    /// True when the attachment filename has an image extension.
    pub fn is_image(&self) -> bool {
        is_image_name(&self.name)
    }
}
