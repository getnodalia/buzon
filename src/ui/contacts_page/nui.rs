// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The address book's list drawn in Nodalia UI, for those who ask for it
//! (`BUZON_NUI=1`).
//!
//! It shows the page's own store and picks lines in its own selection, so the
//! card at the right, the bulk actions, the menus and dragging to the sidebar
//! work as with the GTK rows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use buzon_nui::contacts::{self, Row};
use buzon_nui::list::{Action, Face};
use ndl::prelude::*;

use super::rows::{DragKeys, Line, LineKind};
use super::types::ContactsPageInput;
use super::ContactsPage;
use crate::ui::nui::{upload, Surface, Themed};

/// What the list reads and picks in.
#[derive(Clone)]
struct Model {
    store: gtk::gio::ListStore,
    selection: gtk::MultiSelection,
    /// The line a range is picked from and the arrows move from.
    anchor: Rc<Cell<u32>>,
    reveal: Rc<Cell<Option<usize>>>,
}

impl Model {
    fn line<T>(&self, at: u32, read: impl FnOnce(&Line) -> T) -> Option<T> {
        let item = self
            .store
            .item(at)?
            .downcast::<gtk::glib::BoxedAnyObject>()
            .ok()?;
        let line = item.borrow::<Line>();
        Some(read(&line))
    }

    /// The entry the line at `at` shows; `None` for a heading or a note.
    fn entry(&self, at: u32) -> Option<usize> {
        self.line(at, |l| l.idx.get()).flatten()
    }

    /// Where the arrows start: the anchor while it is selected, else the
    /// first selected line.
    fn cursor(&self) -> Option<u32> {
        let anchor = self.anchor.get();
        if anchor < self.store.n_items() && self.selection.is_selected(anchor) {
            return Some(anchor);
        }
        let picked = self.selection.selection();
        (picked.size() > 0).then(|| picked.minimum())
    }

    /// Selects the entry at `to`, or everything from the anchor to it.
    fn go(&self, to: u32, range: bool) {
        if range {
            let from = self
                .anchor
                .get()
                .min(self.store.n_items().saturating_sub(1));
            let wanted = gtk::Bitset::new_empty();
            for at in from.min(to)..=from.max(to) {
                if self.entry(at).is_some() {
                    wanted.add(at);
                }
            }
            let all = gtk::Bitset::new_range(0, self.store.n_items());
            self.selection.set_selection(&wanted, &all);
        } else {
            self.anchor.set(to);
            self.selection.select_item(to, true);
        }
        self.reveal.set(Some(to as usize));
    }

    /// The nearest entry from `from`, walking by `step`.
    fn next_entry(&self, from: u32, step: i64) -> Option<u32> {
        let mut at = i64::from(from);
        while (0..i64::from(self.store.n_items())).contains(&at) {
            let here = u32::try_from(at).ok()?;
            if self.entry(here).is_some() {
                return Some(here);
            }
            at += step;
        }
        None
    }
}

pub(super) struct NuiList {
    surface: Rc<Surface>,
}

impl NuiList {
    pub(super) fn redraw(&self) {
        self.surface.redraw();
    }

    pub(super) fn widget(&self) -> &gtk::GLArea {
        &self.surface.area
    }
}

impl ContactsPage {
    /// Puts the Nodalia UI list where the GTK one is.
    pub(super) fn add_nui_list(
        &mut self,
        list: &gtk::ListView,
        input: &relm4::Sender<ContactsPageInput>,
    ) {
        let Some(scroller) = list.parent() else {
            return;
        };
        let Some(column) = scroller.parent().and_downcast::<gtk::Box>() else {
            return;
        };
        let model = Model {
            store: self.store.clone(),
            selection: self.selection.clone(),
            anchor: Default::default(),
            reveal: Default::default(),
        };

        let drawn = model.clone();
        let out = input.clone();
        let mut themed = Themed::default();
        let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            draw(ui, look, &drawn, &out);
        });
        surface.area.set_vexpand(true);
        scroller.set_visible(false);
        column.append(&surface.area);

        wire_keys(&surface.area, &model, input);
        wire_drag(&surface, &model, &self.drag);

        let redraw = Rc::downgrade(&surface);
        model.store.connect_items_changed(move |_, _, _, _| {
            if let Some(s) = redraw.upgrade() {
                s.redraw();
            }
        });
        let redraw = Rc::downgrade(&surface);
        model.selection.connect_selection_changed(move |_, _, _| {
            if let Some(s) = redraw.upgrade() {
                s.redraw();
            }
        });
        self.nui = Some(NuiList { surface });
    }
}

fn draw(
    ui: &mut egui::Ui,
    look: &buzon_nui::look::Look,
    model: &Model,
    input: &relm4::Sender<ContactsPageInput>,
) {
    let ctx = ui.ctx().clone();
    let lines: Vec<Row> = (0..model.store.n_items())
        .filter_map(|at| {
            let chosen = model.selection.is_selected(at);
            model.line(at, |line| row_of(&ctx, line, chosen))
        })
        .collect();
    let mut actions = Vec::new();
    contacts::rows(ui, look, &lines, model.reveal.take(), &mut actions);
    for action in actions {
        match action {
            Action::Pick { id, toggle, range } => {
                let Ok(at) = u32::try_from(id) else { continue };
                if toggle && !range {
                    model.anchor.set(at);
                    if model.selection.is_selected(at) {
                        model.selection.unselect_item(at);
                    } else {
                        model.selection.select_item(at, false);
                    }
                } else {
                    model.go(at, range);
                    model.reveal.set(None);
                }
            }
            Action::Context(id, x, y) => {
                if let Some(idx) = u32::try_from(id).ok().and_then(|at| model.entry(at)) {
                    let _ = input.send(ContactsPageInput::RowMenu {
                        idx,
                        x: x.into(),
                        y: y.into(),
                    });
                }
            }
            _ => {}
        }
        ui.ctx().request_repaint();
    }
}

fn row_of(ctx: &egui::Context, line: &Line, chosen: bool) -> Row {
    match line.kind {
        LineKind::Heading => Row::Heading(line.title.clone()),
        LineKind::Note => Row::Note(line.title.clone()),
        LineKind::Failure => Row::Failure {
            name: line.title.clone(),
            why: line.subtitle.clone(),
        },
        LineKind::Entry { photo_key, group } => {
            let photo = (photo_key != 0)
                .then(|| crate::services::avatar::photo_thumbnail(photo_key))
                .flatten()
                .flatten()
                .and_then(|texture| upload(ctx, &format!("contact-{photo_key}"), &texture));
            let face = match photo {
                Some(picture) => Face::Picture(picture),
                None if group => Face::Group,
                None => Face::Named(line.title.clone()),
            };
            Row::Entry {
                name: line.title.clone(),
                detail: line.subtitle.clone(),
                face,
                chosen,
            }
        }
    }
}

/// Delete, and the arrows the GTK view would have answered itself.
fn wire_keys(area: &gtk::GLArea, model: &Model, input: &relm4::Sender<ContactsPageInput>) {
    use gtk::gdk::{Key, ModifierType};

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let model = model.clone();
    let input = input.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let shift = state.contains(ModifierType::SHIFT_MASK);
        let control = state.contains(ModifierType::CONTROL_MASK);
        let last = model.store.n_items().saturating_sub(1);
        let cursor = model.cursor();
        let to = match key {
            Key::Delete | Key::KP_Delete => {
                let _ = input.send(ContactsPageInput::DeleteSelected);
                return gtk::glib::Propagation::Stop;
            }
            Key::a | Key::A if control => {
                model.go(last, false);
                model.anchor.set(0);
                model.go(last, true);
                return gtk::glib::Propagation::Stop;
            }
            Key::Down | Key::KP_Down if !control => {
                model.next_entry(cursor.map_or(0, |at| at + 1), 1)
            }
            Key::Up | Key::KP_Up if !control => cursor
                .and_then(|at| at.checked_sub(1))
                .and_then(|at| model.next_entry(at, -1)),
            Key::Home | Key::KP_Home => model.next_entry(0, 1),
            Key::End | Key::KP_End => model.next_entry(last, -1),
            _ => return gtk::glib::Propagation::Proceed,
        };
        if let Some(to) = to {
            model.go(to, shift);
        }
        gtk::glib::Propagation::Stop
    });
    area.add_controller(keys);
}

/// Dragging a line to a book or group in the sidebar, with the load a GTK
/// row's drag carries.
fn wire_drag(surface: &Rc<Surface>, model: &Model, keys: &Rc<RefCell<DragKeys>>) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE);
    let held: Rc<RefCell<(String, String)>> = Default::default();

    let target = Rc::downgrade(surface);
    let from = model.clone();
    let keys = Rc::downgrade(keys);
    let taken = held.clone();
    drag.connect_prepare(move |_, x, y| {
        let surface = target.upgrade()?;
        let at = egui::pos2(x as f32, y as f32);
        let at = u32::try_from(contacts::row_at(&surface.context(), at)?).ok()?;
        let load = keys.upgrade()?.borrow().payload(from.entry(at)?)?;
        taken.replace(from.line(at, |l| (l.title.clone(), l.subtitle.clone()))?);
        Some(gtk::gdk::ContentProvider::for_value(&load.to_value()))
    });
    drag.connect_drag_begin(move |_, drag| {
        let (name, detail) = held.take();
        let card = crate::ui::drag_card::card(&name, &detail, "", None);
        gtk::DragIcon::for_drag(drag).set_child(Some(&card));
        drag.set_hotspot(0, 0);
    });
    surface.area.add_controller(drag);
}
