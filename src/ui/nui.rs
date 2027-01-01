// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Nodalia UI inside the GTK window.

mod surface;

use std::sync::OnceLock;

use buzon_nui::look::Look;
use ndl::prelude::*;

pub(crate) use surface::Surface;

/// Whether to draw the interface with Nodalia UI, settled once per run.
///
/// It is, unless no graphics card can draw it or a screen reader is on, which
/// reads the GTK widgets and not what is drawn: then the GTK interface stands.
/// `BUZON_NUI=0` asks for that one, and `BUZON_NUI=1` for this one whatever the
/// screen reader says, even drawn by the processor.
pub(crate) fn wanted() -> bool {
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| {
        let asked = std::env::var("BUZON_NUI").ok();
        match asked.as_deref() {
            Some("0") => false,
            Some("1") => surface::opengl_works(true),
            _ => !screen_reader() && surface::opengl_works(false),
        }
    })
}

/// Whether the desktop says a screen reader is running.
fn screen_reader() -> bool {
    use gtk::gio;
    const SCHEMA: &str = "org.gnome.desktop.a11y.applications";
    // Asking for settings with no schema installed ends the program.
    gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(SCHEMA, true))
        .is_some_and(|schema| schema.has_key("screen-reader-enabled"))
        && gio::Settings::new(SCHEMA).boolean("screen-reader-enabled")
}

/// The look a surface draws with, made anew when the desktop's changes.
#[derive(Default)]
pub(crate) struct Themed(Option<Look>);

impl Themed {
    pub(crate) fn of(&mut self, ui: &egui::Ui) -> &Look {
        let dark = ndl::StyleManager::default().is_dark();
        let still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
        // A context made anew has none of the style.
        if ui.ctx().cumulative_pass_nr() == 0
            || self
                .0
                .as_ref()
                .is_some_and(|l| l.dark() != dark || l.still != still)
        {
            self.0 = None;
        }
        self.0.get_or_insert_with(|| {
            let look = Look::new(dark, still);
            look.apply(ui.ctx());
            ui.ctx().request_repaint();
            look
        })
    }
}

/// The longest side kept of a picture: the circle is 32 points across.
const PICTURE: usize = 96;

/// `texture` as one of egui's, uploaded once and kept with its context.
pub(crate) fn upload(
    ctx: &egui::Context,
    email: &str,
    texture: &gtk::gdk::Texture,
) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("buzon-face", email));
    let from = texture.as_ptr() as usize;
    if let Some((of, handle)) = ctx.data(|d| d.get_temp::<(usize, egui::TextureHandle)>(id)) {
        if of == from {
            return Some(handle);
        }
    }
    let image = image_of(texture, PICTURE)?;
    let handle = ctx.load_texture(email, image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, (from, handle.clone())));
    Some(handle)
}

/// The pixels of `texture`, neither side longer than `longest`.
pub(crate) fn image_of(texture: &gtk::gdk::Texture, longest: usize) -> Option<egui::ColorImage> {
    let mut download = gtk::gdk::TextureDownloader::new(texture);
    download.set_format(gtk::gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (bytes, stride) = download.download_bytes();
    let width = usize::try_from(texture.width()).ok()?;
    let height = usize::try_from(texture.height()).ok()?;
    shrink(&bytes, stride, width, height, longest)
}

/// Premultiplied RGBA averaged down until neither side passes `longest`.
fn shrink(
    bytes: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    longest: usize,
) -> Option<egui::ColorImage> {
    let step = width.max(height).div_ceil(longest).max(1);
    let (w, h) = (width / step, height / step);
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0usize; 4];
            for row in 0..step {
                let at = (y * step + row) * stride + x * step * 4;
                for pixel in bytes.get(at..at + step * 4)?.as_chunks::<4>().0 {
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += usize::from(*value);
                    }
                }
            }
            out.extend(sum.map(|total| (total / (step * step)) as u8));
        }
    }
    Some(egui::ColorImage::from_rgba_premultiplied([w, h], &out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_picture_is_averaged_down() {
        // 192 by 192, left half black and right half white, with padded rows.
        let stride = 192 * 4 + 8;
        let mut bytes = vec![0u8; stride * 192];
        for row in bytes.chunks_mut(stride) {
            row[96 * 4..192 * 4].fill(255);
        }
        let image = shrink(&bytes, stride, 192, 192, PICTURE).unwrap();
        assert_eq!(image.size, [96, 96]);
        assert_eq!(image.pixels[0].to_array(), [0; 4]);
        assert_eq!(image.pixels[95].to_array(), [255; 4]);
    }

    #[test]
    fn a_short_buffer_is_no_picture() {
        assert!(shrink(&[0; 12], 8, 2, 2, PICTURE).is_none());
        assert!(shrink(&[], 0, 0, 0, PICTURE).is_none());
    }
}
