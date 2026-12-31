// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The thumbnail wall drawn in Nodalia UI, for those who ask for it
//! (`BUZON_NUI=1`).
//!
//! The GTK grid is still built, unseen: it renders the thumbnails, and every
//! click here sends what a click there would. The table stays GTK.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use buzon_nui::gallery::{self, Action, File, Kind};
use buzon_nui::reader::empty_page;
use egui::load::SizedTexture;
use ndl::prelude::*;
use relm4::ComponentSender;

use crate::i18n::i18n;
use crate::models::GalleryItem;
use crate::ui::nui::{image_of, Surface, Themed};

use super::labels::{folder_label, type_names};
use super::msg::key_of;
use super::{
    cached_thumbnail, is_pdf_name, thumb_cache_key, AttachmentsGallery, AttachmentsGalleryWidgets,
    FileKey, GalleryInput,
};

/// The longest side of a thumbnail on the card: the widest cell is 380 points.
const LONGEST: usize = 480;

/// One file as last read from the gallery.
struct Entry {
    name: String,
    sender: String,
    subject: String,
    meta: String,
    icon: &'static str,
    /// Where its picture is kept in the render cache, when it has one.
    picture: Option<u64>,
    held: bool,
    deleting: bool,
}

/// What the wall is drawn from.
#[derive(Default)]
struct Shot {
    files: Vec<Entry>,
    page: &'static str,
    chrome: bool,
    kind: usize,
    narrowest: f32,
    /// There is another page, and none on its way.
    more: bool,
    previewing: bool,
}

pub(super) struct NuiGallery {
    surface: Rc<Surface>,
    shot: Rc<RefCell<Shot>>,
}

impl NuiGallery {
    /// Puts the wall where the grid's pages are.
    pub(super) fn new(
        pages: &gtk::Stack,
        types: &gtk::DropDown,
        sender: &ComponentSender<AttachmentsGallery>,
    ) -> Option<Self> {
        let column = pages.parent().and_downcast::<gtk::Box>()?;
        let shot: Rc<RefCell<Shot>> = Default::default();

        let drawn = shot.clone();
        let input = sender.input_sender().clone();
        let types = types.downgrade();
        let pictures: RefCell<HashMap<u64, egui::TextureHandle>> = Default::default();
        let mut themed = Themed::default();
        let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            let mut actions = Vec::new();
            if let Ok(shot) = drawn.try_borrow() {
                draw(ui, look, &shot, &mut pictures.borrow_mut(), &mut actions);
            }
            for action in actions {
                match action {
                    Action::Kind(at) => {
                        if let (Some(types), Ok(at)) = (types.upgrade(), u32::try_from(at)) {
                            types.set_selected(at);
                        }
                    }
                    Action::Near => {
                        let Ok(mut shot) = drawn.try_borrow_mut() else {
                            continue;
                        };
                        if std::mem::take(&mut shot.more) {
                            let _ = input.send(GalleryInput::LoadMore);
                        }
                        continue;
                    }
                    other => {
                        if let Some(message) = message(other) {
                            let _ = input.send(message);
                        }
                    }
                }
                ui.ctx().request_repaint();
            }
        });
        column.insert_child_after(&surface.area, Some(pages));
        wire_keys(&surface.area, &shot, sender);
        Some(Self { surface, shot })
    }

    pub(super) fn widget(&self) -> &gtk::GLArea {
        &self.surface.area
    }

    /// Reads the files again: the list, or a file's state, changed.
    pub(super) fn rebuild(&self, items: &[GalleryItem], deleting: &[FileKey]) {
        let files = items
            .iter()
            .map(|item| entry(item, deleting.contains(&key_of(item))))
            .collect();
        self.shot.borrow_mut().files = files;
        self.surface.redraw();
    }
}

impl AttachmentsGallery {
    /// Hands the wall what changes without a rebuild, and shows it or the table.
    pub(super) fn refresh_nui(&self, widgets: &AttachmentsGalleryWidgets) {
        let Some(nui) = &self.nui else {
            return;
        };
        let grid = !self.view_table;
        widgets.pages.set_visible(!grid);
        widgets.type_dropdown.set_visible(!grid);
        nui.surface.area.set_visible(grid);
        {
            let mut shot = nui.shot.borrow_mut();
            shot.page = self.page();
            shot.chrome = self.show_chrome();
            shot.kind = self.type_filter as usize;
            shot.narrowest = self.thumb_width as f32;
            shot.more = self.has_more() && !self.loading_more;
            shot.previewing = self.preview.is_some();
        }
        nui.surface.redraw();
    }
}

fn entry(item: &GalleryItem, deleting: bool) -> Entry {
    let mut meta = vec![folder_label(item)];
    let date = crate::models::gallery_item_date_label(item);
    if !date.is_empty() {
        meta.push(date);
    }
    meta.push(crate::models::gallery_item_human_size(item));
    Entry {
        name: item.name.clone(),
        sender: item.from_name.trim().to_owned(),
        subject: item.subject.trim().to_owned(),
        meta: meta.join(" · "),
        icon: drawing_for(&item.name),
        picture: item
            .data
            .as_ref()
            .filter(|_| item.is_image() || is_pdf_name(&item.name))
            .map(|data| thumb_cache_key(data)),
        held: item.data.is_some(),
        deleting,
    }
}

/// Nodalia's drawing for a file by its name.
fn drawing_for(name: &str) -> &'static str {
    let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match extension.as_str() {
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" => "file-text",
        "xls" | "xlsx" | "ods" | "csv" => "spreadsheet",
        "zip" | "gz" | "tar" | "7z" | "rar" | "xz" | "bz2" => "archive",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "music",
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" => "film",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "ico" => {
            "image"
        }
        "ics" => "calendar",
        _ => "file",
    }
}

fn draw(
    ui: &mut egui::Ui,
    look: &buzon_nui::look::Look,
    shot: &Shot,
    pictures: &mut HashMap<u64, egui::TextureHandle>,
    actions: &mut Vec<Action>,
) {
    let ctx = ui.ctx().clone();
    // A context made anew holds none of the pictures.
    if ctx.cumulative_pass_nr() == 0 {
        pictures.clear();
    }
    let mut body = ui.max_rect().shrink2(egui::vec2(18.0, 8.0));
    if shot.chrome {
        let kinds: Vec<Kind> = type_names()
            .into_iter()
            .map(|name| Kind { name, count: None })
            .collect();
        let start = egui::pos2(body.left(), body.top() + 16.0);
        gallery::chips(ui, look, start, &kinds, shot.kind, actions);
        body.min.y += 44.0;
    }
    let (icon, title, why) = match shot.page {
        "loading" => ("attach", i18n("Loading attachments…"), String::new()),
        "empty" => (
            "attach",
            i18n("No attachments"),
            i18n("Attachments from your inboxes will appear here."),
        ),
        "noresults" => (
            "search",
            i18n("No matching attachments"),
            i18n("Try a different search, or check which accounts and folders the footer is pulling from."),
        ),
        _ => {
            let mut seen = HashSet::new();
            let mut waiting = false;
            gallery::wall(
                ui,
                look,
                body,
                shot.files.len(),
                shot.narrowest,
                &mut |at| {
                    let entry = &shot.files[at];
                    let thumbnail = entry.picture.and_then(|key| {
                        seen.insert(key);
                        if let Some(handle) = pictures.get(&key) {
                            return Some(SizedTexture::from_handle(handle));
                        }
                        let Some(render) = cached_thumbnail(key) else {
                            waiting = true;
                            return None;
                        };
                        let image = image_of(&render?, LONGEST)?;
                        let handle = ctx.load_texture(
                            "buzon-thumbnail",
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                        let sized = SizedTexture::from_handle(&handle);
                        pictures.insert(key, handle);
                        Some(sized)
                    });
                    File {
                        id: at as u64,
                        name: entry.name.clone(),
                        sender: entry.sender.clone(),
                        subject: entry.subject.clone(),
                        meta: entry.meta.clone(),
                        icon: entry.icon,
                        thumbnail,
                        held: entry.held,
                        deleting: entry.deleting,
                    }
                },
                actions,
            );
            // Only what is on screen stays on the graphics card.
            pictures.retain(|key, _| seen.contains(key));
            if waiting {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
            return;
        }
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        empty_page(ui, look, icon, &title, &why);
    });
}

/// The gallery's own message for what was done on the wall.
fn message(action: Action) -> Option<GalleryInput> {
    let index = |id: u64| usize::try_from(id).ok();
    Some(match action {
        Action::Show(id) => GalleryInput::Activate(u32::try_from(id).ok()?),
        Action::OpenExternal(id) => GalleryInput::OpenExternal(index(id)?),
        Action::Open(id) => GalleryInput::OpenItem(index(id)?),
        Action::Save(id) => GalleryInput::DownloadItem(index(id)?),
        Action::Message(id) => GalleryInput::GoToItem(index(id)?),
        Action::Menu(id, x, y) => GalleryInput::ContextMenu {
            index: index(id)?,
            x: x.into(),
            y: y.into(),
        },
        Action::Kind(_) | Action::Near | Action::Search => return None,
    })
}

/// With the preview open over the wall, its keys are the preview's.
fn wire_keys(
    area: &gtk::GLArea,
    shot: &Rc<RefCell<Shot>>,
    sender: &ComponentSender<AttachmentsGallery>,
) {
    use gtk::gdk::Key;

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let shot = shot.clone();
    let input = sender.input_sender().clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if !shot.borrow().previewing {
            return gtk::glib::Propagation::Proceed;
        }
        let message = match key {
            Key::Left => GalleryInput::Prev,
            Key::Right => GalleryInput::Next,
            Key::Escape => GalleryInput::ClosePreview,
            _ => return gtk::glib::Propagation::Proceed,
        };
        let _ = input.send(message);
        gtk::glib::Propagation::Stop
    });
    area.add_controller(keys);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_file_has_a_drawing() {
        for name in [
            "a.pdf", "a.DOCX", "a.txt", "a.xlsx", "a.zip", "a.mp3", "a.mp4", "a.png", "a.ics",
            "a.bin", "a",
        ] {
            assert!(buzon_nui::has_icon(drawing_for(name)), "{name}");
        }
    }
}
