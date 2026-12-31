// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The rows of the message list drawn in Nodalia UI (see [`crate::ui::nui::wanted`]).
//!
//! It shows the list's own model and picks rows in its own selection, so the
//! reader, the bulk bar, the menus and the keys work as with the GTK rows. The
//! search field and the bars stay GTK's, and so does the one-line layout.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use buzon_nui::list::{self, Action, Face, Item, Rows};
use egui::Color32;
use ndl::prelude::*;

use super::types::MessageListInput;
use super::BulkAction;
use crate::models::Importance;
use crate::ui::message_row::{
    face_email, face_name, known_picture, name_line, swipe_progress_px, RowData, RowLook,
    RowShared, SwipeTracker, SWIPE_ARM, SWIPE_MAX,
};
use crate::ui::nui::{upload, Surface, Themed};

/// What the frames and the keys share.
#[derive(Default)]
struct View {
    /// The headings, worked out once for a model.
    heads: RefCell<Option<Vec<(usize, String)>>>,
    /// A row to scroll to in the next frame.
    reveal: Cell<Option<usize>>,
    /// The row a range is picked from and the arrows move from.
    anchor: Cell<usize>,
    /// Conversations already asked about since the model last changed.
    wanted: RefCell<HashSet<(u32, String)>>,
    colours: RefCell<HashMap<u32, String>>,
    at_bottom: Cell<bool>,
    near_end: Cell<bool>,
    /// Addresses whose picture has been looked up, so that a sender with none
    /// is asked about once and not on every frame.
    asked: RefCell<HashSet<String>>,
    face_gen: Cell<u64>,
    /// What to redraw when a picture arrives.
    surface: RefCell<Weak<Surface>>,
    on_bar: Cell<bool>,
    /// The message being swiped and how far, left of its place when negative.
    swipe: Cell<Option<((u32, u32), f32)>>,
}

pub(super) struct NuiRows {
    surface: Rc<Surface>,
    view: Rc<View>,
    shown_view: Cell<Option<u64>>,
}

impl NuiRows {
    pub(super) fn new(shared: &Rc<RowShared>, input: &relm4::Sender<MessageListInput>) -> Self {
        let view: Rc<View> = Default::default();
        let anchor: Rc<RefCell<Option<gtk::glib::WeakRef<gtk::GLArea>>>> = Default::default();

        let drawn = view.clone();
        let from = Rc::downgrade(shared);
        let out = input.clone();
        let mut themed = Themed::default();
        let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let Some(shared) = from.upgrade() else { return };
            let look = themed.of(ui);
            draw(ui, look, &drawn, &shared, &out);
        });
        *view.surface.borrow_mut() = Rc::downgrade(&surface);
        let area = surface.area.clone();
        area.set_vexpand(true);
        *anchor.borrow_mut() = Some(area.downgrade());

        wire_keys(&area, shared, &view, input);
        wire_swipe(&surface, shared, &view, input);
        wire_drag(&surface, shared);

        // A new or changed model: the headings and the questions start over.
        let changed = view.clone();
        let redraw = Rc::downgrade(&surface);
        shared.model.connect_items_changed(move |_, _, _, _| {
            changed.heads.take();
            changed.wanted.borrow_mut().clear();
            if let Some(s) = redraw.upgrade() {
                s.redraw();
            }
        });
        // A selection made from elsewhere (j and k, the row after a delete)
        // is brought into view.
        let followed = view.clone();
        let target = Rc::downgrade(&surface);
        shared
            .selection
            .connect_selection_changed(move |selection, _, _| {
                let Some(s) = target.upgrade() else { return };
                let picked = selection.selection();
                if picked.size() == 1 {
                    let at = picked.minimum();
                    if !list::seen(&s.context(), u64::from(at)) {
                        followed.reveal.set(Some(at as usize));
                    }
                }
                s.redraw();
            });
        let redraw = Rc::downgrade(&surface);
        ndl::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(s) = redraw.upgrade() {
                s.redraw();
            }
        });

        Self {
            surface,
            view,
            shown_view: Cell::new(None),
        }
    }

    pub(super) fn widget(&self) -> &gtk::GLArea {
        &self.surface.area
    }

    /// Takes what the list holds now; `key` names the folder or view on show.
    pub(super) fn sync(&self, key: Option<u64>, colours: &HashMap<u32, String>) {
        // Another folder starts at its top.
        if self.shown_view.replace(key) != key {
            self.view.reveal.set(Some(0));
            self.view.anchor.set(0);
        }
        if *self.view.colours.borrow() != *colours {
            *self.view.colours.borrow_mut() = colours.clone();
        }
        self.surface.redraw();
    }
}

fn draw(
    ui: &mut egui::Ui,
    look: &buzon_nui::look::Look,
    view: &Rc<View>,
    shared: &Rc<RowShared>,
    input: &relm4::Sender<MessageListInput>,
) {
    if view.heads.borrow().is_none() {
        let rows = shared.model.rows();
        // One above the first row of each run under one date.
        let heads = rows
            .iter()
            .enumerate()
            .filter(|(at, row)| *at == 0 || rows[at - 1].section != row.section)
            .filter_map(|(at, row)| {
                let label = row.section.label();
                (!label.is_empty()).then_some((at, label))
            })
            .collect();
        *view.heads.borrow_mut() = Some(heads);
    }
    let heads = view.heads.borrow();
    let row_look = shared.look.borrow().clone();
    if view.face_gen.replace(row_look.face_gen) != row_look.face_gen {
        view.asked.borrow_mut().clear();
    }
    let ctx = ui.ctx().clone();
    // A list in another order than by date has no month to name.
    let month = |at: usize| {
        if !shared.by_date.get() {
            return None;
        }
        let data = shared.model.row(at)?;
        let latest = data.meta.latest_at.as_ref();
        let when = latest.map_or(data.msg.timestamp, |l| l.0);
        Some(crate::datefmt::month_year(when))
    };
    let rows = Rows {
        len: shared.model.len(),
        heads: heads.as_deref().unwrap_or_default(),
        reveal: view.reveal.take(),
        lines: row_look.preview_lines.min(6) as u8,
        month: &month,
        tags_below: row_look.pills_below,
    };
    let cursor = shared.cursor();
    let mut actions = Vec::new();
    let scrolled = list::rows(
        ui,
        look,
        &rows,
        |at| {
            let data = shared.model.row(at)?;
            // What a GTK row asks for when it comes on screen.
            if let Some(group) = &data.meta.group {
                if view.wanted.borrow_mut().insert(group.clone()) {
                    shared.want(group.clone());
                }
            }
            if data.meta.pending.is_some() {
                shared.finish_later(data.slot());
            }
            let chosen = shared.selection.is_selected(at as u32)
                || cursor == Some((data.msg.account_id, data.msg.id));
            let edge = row_look
                .ringed
                .contains(&data.msg.account_id)
                .then(|| view.colours.borrow().get(&data.msg.account_id).cloned())
                .flatten()
                .and_then(|hex| Color32::from_hex(&hex).ok());
            let mut item = item_of(&data, &row_look, shared);
            item.id = at as u64;
            item.slide = view
                .swipe
                .get()
                .filter(|(key, _)| *key == (data.msg.account_id, data.msg.id))
                .map(|(_, by)| list::Slide {
                    by,
                    delete: deletes(by, shared),
                    armed: f64::from(by.abs()) >= SWIPE_ARM,
                });
            item.chosen = chosen;
            item.edge = edge;
            item.face = face_of(&ctx, view, &data, &row_look);
            Some(item)
        },
        &mut actions,
    );
    drop(heads);

    // The whole folder before a drag, as a thumb shrinking under one would
    // throw the list far down.
    if view.on_bar.replace(scrolled.on_bar) != scrolled.on_bar && scrolled.on_bar {
        let _ = input.send(MessageListInput::ShowWholeList);
    }
    // As `watch_bottom` tells it of the GTK scroller.
    let long = scrolled.total > scrolled.page;
    let bottom = long && scrolled.offset + scrolled.page >= scrolled.total - 1.0;
    if view.at_bottom.replace(bottom) != bottom {
        let _ = input.send(MessageListInput::AtBottom(bottom));
    }
    let near = long && scrolled.offset + scrolled.page >= scrolled.total - 2.0 * scrolled.page;
    if view.near_end.replace(near) != near && near {
        let _ = input.send(MessageListInput::NearEnd);
    }

    for action in actions {
        perform(action, view, shared, input, ui);
    }
}

fn item_of(data: &RowData, look: &RowLook, shared: &RowShared) -> Item {
    let msg = &data.msg;
    let meta = &data.meta;
    let when = match shared.snoozed.borrow().until(msg) {
        Some(until) => crate::models::datetime_list_at(until, ""),
        None => match &meta.latest {
            Some(latest) => latest.clone(),
            None => crate::models::datetime_list(msg),
        },
    };
    let (replied, forwarded) = if meta.key.is_some() {
        (meta.answered, meta.forwarded)
    } else {
        (msg.answered, msg.forwarded)
    };
    let preview = meta.preview.as_deref().unwrap_or(&msg.preview);
    let tags = shared.tags.borrow();
    let pills = msg.pills(&tags);
    // The first tag (in tag order) the message carries tints its row.
    let tint = shared.row_tint.get().then(|| {
        pills.iter().find_map(|pill| match pill {
            crate::models::Pill::Tag(t) => Color32::from_hex(&t.color).ok(),
            crate::models::Pill::Label(_) => None,
        })
    });
    // A result of a search across folders says where it is first (#374), then
    // its tags and labels.
    let folder = look
        .folder_pills
        .get(&(msg.account_id, msg.folder_id))
        .map(|folder| (folder.clone(), Color32::GRAY));
    let tags: Vec<(String, Color32)> = folder
        .into_iter()
        .chain(pills.into_iter().map(|pill| match pill {
            crate::models::Pill::Tag(t) => (
                t.name.clone(),
                Color32::from_hex(&t.color).unwrap_or(Color32::GRAY),
            ),
            crate::models::Pill::Label(name) => {
                let hue = crate::config::TAG_COLORS[crate::models::label_hue(&name)];
                (name, Color32::from_hex(hue).unwrap_or(Color32::GRAY))
            }
        }))
        .collect();
    let receipt =
        crate::models::receipt_mark_of(&shared.receipt_marks.borrow(), msg).map(|m| m.read);
    Item {
        sender: name_line(data, look),
        subject: if look.show_subject {
            msg.subject.clone()
        } else {
            String::new()
        },
        preview: if look.preview_lines > 0 {
            crate::models::preview_display(preview)
        } else {
            String::new()
        },
        when,
        unread: msg.unread || meta.unread,
        starred: (msg.starred || meta.starred) && look.show_stars,
        attachment: msg.has_attachment && look.show_attachments,
        replied,
        forwarded,
        count: meta.count,
        tags,
        child: meta.is_child,
        folds: (look.thread_expansion && meta.expandable).then_some(meta.expanded),
        importance: match msg.importance {
            Importance::High => Some(true),
            Importance::Low => Some(false),
            Importance::Normal => None,
        },
        receipt,
        tint: tint.flatten(),
        // Only the message's own unread state takes a click: on a thread
        // head lit by an unread reply, it would mark the head unread.
        markable: msg.unread && !look.in_drafts,
        ..Item::default()
    }
}

/// The circle of a row: the sender's picture when one is known, your own
/// mailbox's emoji, or initials, as the GTK row's avatar has them.
fn face_of(ctx: &egui::Context, view: &Rc<View>, data: &RowData, look: &RowLook) -> Face {
    if !look.avatars {
        return Face::Hidden;
    }
    let email = face_email(data, look);
    let (picture, lookup) = known_picture(&email, look);
    if let Some(lookup) = lookup {
        if view.asked.borrow_mut().insert(email.clone()) {
            let handle = relm4::spawn(lookup);
            let view = Rc::downgrade(view);
            let asked = email.clone();
            gtk::glib::MainContext::default().spawn_local(async move {
                let Some((answer, view)) = handle.await.ok().zip(view.upgrade()) else {
                    return;
                };
                if answer.record() {
                    view.asked.borrow_mut().remove(&asked);
                }
                let surface = view.surface.borrow().upgrade();
                if let Some(surface) = surface {
                    surface.redraw();
                }
            });
        }
    }
    if let Some(handle) = picture.and_then(|texture| upload(ctx, &email, &texture)) {
        return Face::Picture(handle);
    }
    let own = crate::services::avatar::own_face(&email)
        .and_then(|face| face.emoji.map(|emoji| (emoji, face.color)));
    if let Some((emoji, color)) = own {
        let fill = Color32::from_hex(&color).unwrap_or(Color32::GRAY);
        return Face::Emoji(emoji, fill);
    }
    Face::Named(face_name(data, look))
}

fn perform(
    action: Action,
    view: &View,
    shared: &RowShared,
    input: &relm4::Sender<MessageListInput>,
    ui: &egui::Ui,
) {
    let row = |id: u64| shared.model.row(id as usize);
    match action {
        Action::Pick { id, toggle, range } => {
            let _ = input.send(MessageListInput::PointerPressed {
                extend: toggle || range,
            });
            let at = id as u32;
            if range {
                let from = view.anchor.get() as u32;
                let first = from.min(at);
                shared
                    .selection
                    .select_range(first, from.max(at) - first + 1, true);
            } else {
                view.anchor.set(id as usize);
                if !toggle {
                    shared.selection.select_item(at, true);
                } else if shared.selection.is_selected(at) {
                    shared.selection.unselect_item(at);
                } else {
                    shared.selection.select_item(at, false);
                }
            }
        }
        Action::Activate(id) => {
            let _ = input.send(MessageListInput::RowActivated(id as i32));
        }
        Action::Context(id, x, y) => {
            if let Some(data) = row(id) {
                let _ = input.send(MessageListInput::ContextMenu {
                    x: x.into(),
                    y: y.into(),
                    key: (data.msg.account_id, data.msg.id),
                });
            }
        }
        Action::Fold(id) => {
            if let Some(key) = row(id).and_then(|d| d.meta.key.clone()) {
                let _ = input.send(MessageListInput::ToggleThread(key));
            }
        }
        Action::ReadDot(id) => {
            if let Some(data) = row(id) {
                let _ = input.send(MessageListInput::RowAction {
                    action: super::RowAction::ToggleRead,
                    message: Box::new(crate::models::Message::clone(&data.msg)),
                });
            }
        }
        _ => {}
    }
    ui.ctx().request_repaint();
}

/// The list's keys, and the arrows the GTK view would have answered itself.
fn wire_keys(
    area: &gtk::GLArea,
    shared: &Rc<RowShared>,
    view: &Rc<View>,
    input: &relm4::Sender<MessageListInput>,
) {
    use gtk::gdk::{Key, ModifierType};

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let shared = Rc::downgrade(shared);
    let view = view.clone();
    let input = input.clone();
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(shared) = shared.upgrade() else {
            return gtk::glib::Propagation::Proceed;
        };
        let shift = state.contains(ModifierType::SHIFT_MASK);
        let control = state.contains(ModifierType::CONTROL_MASK);
        let len = shared.model.len();
        let cursor = view.cursor(&shared);
        let go = |to: usize| {
            view.reveal.set(Some(to));
            if shift {
                let from = view.anchor.get().min(len.saturating_sub(1));
                let first = from.min(to);
                shared.selection.select_range(
                    first as u32,
                    (from.max(to) - first + 1) as u32,
                    true,
                );
            } else {
                view.anchor.set(to);
                shared.selection.select_item(to as u32, true);
            }
        };
        match key {
            Key::Delete | Key::KP_Delete if shift => {
                let _ = input.send(MessageListInput::Bulk(BulkAction::DeleteForever));
            }
            Key::Delete | Key::KP_Delete | Key::BackSpace => {
                let _ = input.send(MessageListInput::ResolveDelete);
            }
            Key::Down | Key::KP_Down if !control && len > 0 => {
                go(cursor.map_or(0, |at| (at + 1).min(len - 1)));
            }
            Key::Up | Key::KP_Up if !control && len > 0 => {
                go(cursor.map_or(0, |at| at.saturating_sub(1)));
            }
            Key::Home | Key::KP_Home if len > 0 => go(0),
            Key::End | Key::KP_End if len > 0 => go(len - 1),
            Key::a | Key::A if control => {
                shared.selection.select_all();
            }
            Key::Return | Key::KP_Enter => {
                if let Some(at) = cursor {
                    let _ = input.send(MessageListInput::RowActivated(at as i32));
                }
            }
            // Right and Left open out and fold conversations (#540).
            Key::Right | Key::KP_Right | Key::Left | Key::KP_Left
                if !shift && !control && shared.look.borrow().thread_expansion =>
            {
                let open = matches!(key, Key::Right | Key::KP_Right);
                let meta = cursor
                    .and_then(|at| shared.model.row(at))
                    .map(|d| d.meta.clone());
                match meta {
                    Some(m) if m.expandable && m.expanded != open => {
                        if let Some(key) = m.key {
                            let _ = input.send(MessageListInput::ToggleThread(key));
                        }
                    }
                    _ => return gtk::glib::Propagation::Proceed,
                }
            }
            _ => return gtk::glib::Propagation::Proceed,
        }
        gtk::glib::Propagation::Stop
    });
    area.add_controller(keys);
}

impl View {
    /// Where the arrows start: the anchor while it is selected, else the first
    /// selected row.
    fn cursor(&self, shared: &RowShared) -> Option<usize> {
        let anchor = self.anchor.get();
        if anchor < shared.model.len() && shared.selection.is_selected(anchor as u32) {
            return Some(anchor);
        }
        let picked = shared.selection.selection();
        (picked.size() > 0).then(|| picked.minimum() as usize)
    }
}

/// Whether the swipe towards `by` deletes; otherwise it archives (#swipe).
fn deletes(by: f32, shared: &RowShared) -> bool {
    (by < 0.0) != shared.swipe_reversed.get()
}

/// Swiping a row aside, with a drag or two fingers, as the GTK rows take it.
fn wire_swipe(
    surface: &Rc<Surface>,
    shared: &Rc<RowShared>,
    view: &Rc<View>,
    input: &relm4::Sender<MessageListInput>,
) {
    let from = Rc::downgrade(shared);
    let distance = move || {
        let factor = from.upgrade().map_or(1.0, |s| s.swipe_sensitivity.get());
        SWIPE_MAX * factor
    };

    let target = Rc::downgrade(surface);
    let from = Rc::downgrade(shared);
    let held = view.clone();
    let update = move |progress: f64| {
        let Some((surface, shared)) = target.upgrade().zip(from.upgrade()) else {
            return;
        };
        if !shared.swipe_enabled.get() {
            return;
        }
        // The row under the pointer as the swipe starts keeps it.
        let key = held.swipe.get().map(|(key, _)| key).or_else(|| {
            let at = list::row_at(&surface.context(), surface.pointer())?;
            let data = shared.model.row(at as usize)?;
            Some((data.msg.account_id, data.msg.id))
        });
        if let Some(key) = key {
            let px = swipe_progress_px(progress, shared.swipe_sensitivity.get());
            held.swipe.set(Some((key, -px as f32)));
            surface.redraw();
        }
    };

    let target = Rc::downgrade(surface);
    let from = Rc::downgrade(shared);
    let held = view.clone();
    let out = input.clone();
    let end = move || {
        let Some((surface, shared)) = target.upgrade().zip(from.upgrade()) else {
            return;
        };
        let Some((key, by)) = held.swipe.take() else {
            return;
        };
        surface.redraw();
        if f64::from(by.abs()) < SWIPE_ARM {
            return;
        }
        let row = shared
            .model
            .rows()
            .iter()
            .find(|row| (row.msg.account_id, row.msg.id) == key)
            .map(|row| crate::models::Message::clone(&row.msg));
        if let Some(message) = row {
            let _ = out.send(MessageListInput::RowAction {
                action: if deletes(by, &shared) {
                    super::RowAction::Delete
                } else {
                    super::RowAction::Archive
                },
                message: Box::new(message),
            });
        }
    };
    SwipeTracker::new(&surface.area, distance, update, end);
}

/// Dragging a row onto a folder, with the same load as a GTK row's drag.
fn wire_drag(surface: &Rc<Surface>, shared: &Rc<RowShared>) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gtk::gdk::DragAction::MOVE);
    let held: Rc<RefCell<Option<Rc<RowData>>>> = Default::default();

    let target = Rc::downgrade(surface);
    let from = Rc::downgrade(shared);
    let taken = held.clone();
    drag.connect_prepare(move |_, x, y| {
        let (surface, shared) = (target.upgrade()?, from.upgrade()?);
        let at = egui::pos2(x as f32, y as f32);
        // A press on the scroll bar drags that, not the row beside it.
        if at.x >= surface.area.width() as f32 - list::BAR {
            return None;
        }
        // Sideways is a swipe's, while rows take them.
        let moved = surface.pointer() - at;
        if shared.swipe_enabled.get() && moved.x.abs() > moved.y.abs() {
            return None;
        }
        let data = shared
            .model
            .row(list::row_at(&surface.context(), at)? as usize)?;
        let load = shared.drag_payload_of(&data);
        taken.replace(Some(data));
        Some(load)
    });
    let from = Rc::downgrade(shared);
    drag.connect_drag_begin(move |_, drag| {
        let Some((data, shared)) = held.take().zip(from.upgrade()) else {
            return;
        };
        let name = name_line(&data, &shared.look.borrow());
        let card = crate::ui::drag_card::card(&data.msg.subject, &name, &data.msg.from_addr, None);
        gtk::DragIcon::for_drag(drag).set_child(Some(&card));
        drag.set_hotspot(0, 0);
    });
    surface.area.add_controller(drag);
}
