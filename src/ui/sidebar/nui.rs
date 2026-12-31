// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The sidebar drawn in Nodalia UI (see [`crate::ui::nui::wanted`]).
//!
//! The GTK rows go on being built underneath and this reads the same state they
//! are built from, sending the same messages, so what a click does is one thing
//! in both. The icon rail and the empty state stay GTK's.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use buzon_nui::list::Face;
use buzon_nui::sidebar::{Action, Entry, Mark, Model, Row};
use buzon_nui::{list, look, sidebar};
use egui::{Color32, Pos2};

use super::account_section::account_menu_items;
use super::dnd::{dragged_folder, folder_drop_zone, FolderDrop};
use super::menus::{folder_menu_items, folder_sort_menu, show_sidebar_menu};
use super::tree::{folder_depth, hidden_by_collapse, is_main_row, nests_in_inbox, path_is_under};
use super::types::{row_title, select_msg, toggle_msg, UnifiedRow};
use super::unified::{inbox_menu_items, unified_menu_items};
use super::widgets::account_gravatar;
use super::*;
use crate::ui::contacts_page::{dragged_contacts, DropOn};
use crate::ui::nui::{upload, Surface, Themed};

type Act = Rc<dyn Fn()>;
type Menu = Rc<dyn Fn(&gtk::Widget, f64, f64)>;
type Drop = Rc<dyn Fn(String)>;

/// What a line of the view does.
#[derive(Default, Clone)]
struct Line {
    choose: Option<Act>,
    fold: Option<Act>,
    menu: Option<Menu>,
    drop: Option<Drop>,
    /// Mail can be dropped here; the Folders heading takes only folders.
    refuses_mail: bool,
    /// What a drag of this row carries.
    drag: Option<(String, String)>,
    /// A folder of an account, for placing a folder dragged over it.
    folder: Option<Rc<FolderAt>>,
    /// Where contacts dropped here go.
    contacts: Option<DropOn>,
    /// The folded account a drag resting here opens.
    expand: Option<u32>,
    /// Its name, shown in the rail, where there is no room for it.
    tip: String,
}

/// A folder's place in its account's list, as a dragged folder needs it.
struct FolderAt {
    account: u32,
    folder: Folder,
    /// The folders that list can nest others under.
    parents: Rc<Vec<String>>,
    hierarchy: FolderHierarchy,
    depth: usize,
}

/// The view's model, and what each of its ids stands for.
#[derive(Default)]
struct Shown {
    model: Model,
    lines: Vec<Line>,
    /// Account pictures, for the frame to upload: the entry each is for.
    faces: Vec<(usize, String, gtk::gdk::Texture)>,
}

impl Shown {
    fn line(&mut self, line: Line) -> u64 {
        self.lines.push(line);
        self.lines.len() as u64 - 1
    }

    fn row(&mut self, mut row: Row, mut line: Line) {
        line.tip.clone_from(&row.name);
        row.id = self.line(line);
        self.model.entries.push(Entry::Row(row));
    }

    fn place(&mut self, mut row: Row, mut line: Line) {
        line.tip.clone_from(&row.name);
        row.id = self.line(line);
        self.model.places.push(row);
    }

    fn group(&mut self, name: String, open: bool, icon: &'static str, mut line: Line) {
        line.tip.clone_from(&name);
        let id = self.line(line);
        self.model.entries.push(Entry::Group {
            id,
            name,
            open,
            icon,
        });
    }

    fn gap(&mut self) {
        if !matches!(self.model.entries.last(), None | Some(Entry::Gap)) {
            self.model.entries.push(Entry::Gap);
        }
    }
}

pub(super) struct NuiSidebar {
    surface: Rc<Surface>,
    shown: Rc<RefCell<Shown>>,
}

impl NuiSidebar {
    pub(super) fn new(sender: &ComponentSender<Sidebar>) -> Self {
        let shown: Rc<RefCell<Shown>> = Default::default();
        let drawn = shown.clone();
        let out = sender.clone();
        let mark: Rc<Cell<Option<Mark>>> = Default::default();
        let marked = mark.clone();
        let area: Rc<RefCell<Option<gtk::Widget>>> = Default::default();
        let anchor = area.clone();
        let mut themed = Themed::default();
        let surface = Surface::new(look::fonts(), move |ui| {
            // Nothing behind it: the window's ground, themed as it may be.
            let look = themed.of(ui);
            {
                let mut shown = drawn.borrow_mut();
                let Shown { model, faces, .. } = &mut *shown;
                model.mark = marked.get();
                for (at, key, texture) in faces.iter() {
                    if let Some(handle) = upload(ui.ctx(), key, texture) {
                        if let Some(Entry::Account { face, .. }) = model.entries.get_mut(*at) {
                            *face = Face::Picture(handle);
                        }
                    }
                }
            }
            let mut actions = Vec::new();
            sidebar::show(ui, look, &drawn.borrow().model, &mut actions);
            for action in actions {
                perform(&drawn, &out, &anchor, action);
            }
        });
        surface.area.set_vexpand(true);
        *area.borrow_mut() = Some(surface.area.clone().upcast());

        wire_drop(&surface, &shown, &mark, sender);
        wire_drag(&surface, &shown);
        wire_rail(&surface, &shown, sender);

        let redraw = Rc::downgrade(&surface);
        ndl::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(s) = redraw.upgrade() {
                s.redraw();
            }
        });

        Self { surface, shown }
    }

    pub(super) fn widget(&self) -> &gtk::GLArea {
        &self.surface.area
    }
}

/// Does what was done in the view. The line is taken out first: a message may
/// rebuild the model while it is still being handled.
fn perform(
    shown: &Rc<RefCell<Shown>>,
    sender: &ComponentSender<Sidebar>,
    anchor: &Rc<RefCell<Option<gtk::Widget>>>,
    action: Action,
) {
    let line = |id: u64| shown.borrow().lines.get(id as usize).cloned();
    match action {
        Action::Choose(id) => {
            if let Some(act) = line(id).and_then(|l| l.choose) {
                act();
            }
        }
        Action::Fold(id) => {
            if let Some(act) = line(id).and_then(|l| l.fold) {
                act();
            }
        }
        Action::Context(id, x, y) => {
            let menu = line(id).and_then(|l| l.menu);
            if let (Some(menu), Some(anchor)) = (menu, anchor.borrow().clone()) {
                // Not from inside the frame being drawn.
                gtk::glib::idle_add_local_once(move || menu(&anchor, x.into(), y.into()));
            }
        }
        Action::Refresh => {
            let _ = sender.output(SidebarOutput::RefreshRequested);
        }
        Action::Compose => {
            let _ = sender.output(SidebarOutput::ComposeRequested);
        }
        Action::ComposeFromTemplate => {
            let _ = sender.output(SidebarOutput::ComposeFromTemplateRequested);
        }
        // The window's header has the menu (`Model::bare`).
        Action::Menu => {}
    }
}

/// What a drag held at `pos` would do, and how it is shown.
fn aim(
    surface: &Surface,
    shown: &Shown,
    payload: &str,
    pos: Pos2,
) -> Option<(u64, FolderDrop, Mark)> {
    let ctx = surface.context();
    let (id, rect) = sidebar::placed_at(&ctx, pos)?;
    let line = shown.lines.get(id as usize)?;
    let into = Some((id, FolderDrop::Into, Mark::Into(id)));
    if payload.starts_with("buzon-move\t") {
        return into.filter(|_| line.drop.is_some() && !line.refuses_mail);
    }
    if dragged_contacts(payload).is_some() {
        return into.filter(|_| line.contacts.is_some());
    }
    dragged_folder(payload)?;
    let Some(at) = &line.folder else {
        return into.filter(|_| line.drop.is_some());
    };
    let frac = f64::from((pos.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
    let zone = folder_drop_zone(
        payload,
        at.account,
        &at.folder,
        &at.parents,
        &at.hierarchy,
        frac,
    );
    let depth = at.depth;
    match zone {
        FolderDrop::Refuse => None,
        FolderDrop::Into => into,
        FolderDrop::Before => {
            let y = rect.top() - 0.5;
            Some((id, zone, Mark::Line { y, depth }))
        }
        FolderDrop::After => {
            // Past the sub-folders shown under it, which is where it lands.
            let mut y = rect.bottom() + 0.5;
            for (next, line) in shown.lines.iter().enumerate().skip(id as usize + 1) {
                let under = line.folder.as_ref().is_some_and(|f| {
                    f.account == at.account
                        && path_is_under(&f.folder.path, &at.folder.path, &at.hierarchy)
                });
                if !under {
                    break;
                }
                if let Some(last) = sidebar::rect_of(&ctx, next as u64) {
                    y = last.bottom() + 0.5;
                }
            }
            Some((id, zone, Mark::Line { y, depth }))
        }
    }
}

/// Whether Ctrl is held: on Wayland a drop's own event carries no keys.
fn control_held(target: &gtk::DropTarget) -> bool {
    let keyboard = target
        .widget()
        .and_then(|w| w.display().default_seat())
        .and_then(|seat| seat.keyboard());
    let state = keyboard
        .map(|k| k.modifier_state())
        .unwrap_or(target.current_event_state());
    (state | target.current_event_state()).contains(gtk::gdk::ModifierType::CONTROL_MASK)
}

/// Mail, folders and contacts dropped on the rows.
fn wire_drop(
    surface: &Rc<Surface>,
    shown: &Rc<RefCell<Shown>>,
    mark: &Rc<Cell<Option<Mark>>>,
    sender: &ComponentSender<Sidebar>,
) {
    use gtk::gdk::DragAction;

    let drop = gtk::DropTarget::new(
        gtk::glib::types::Type::STRING,
        DragAction::MOVE | DragAction::COPY,
    );
    // Read as the drag comes in, so the hover can tell a folder from mail.
    drop.set_preload(true);
    // The account a resting drag is about to open, and its timer.
    let resting: Rc<RefCell<Option<(u32, gtk::glib::SourceId)>>> = Default::default();
    let rest = {
        let resting = resting.clone();
        let input = sender.input_sender().clone();
        move |account: Option<u32>| {
            if resting.borrow().as_ref().map(|(a, _)| *a) == account {
                return;
            }
            if let Some((_, timer)) = resting.borrow_mut().take() {
                timer.remove();
            }
            let Some(account) = account else { return };
            let (held, input) = (resting.clone(), input.clone());
            let wait = std::time::Duration::from_millis(500);
            let timer = gtk::glib::timeout_add_local_once(wait, move || {
                held.borrow_mut().take();
                let _ = input.send(SidebarInput::ExpandForDrop(account));
            });
            *resting.borrow_mut() = Some((account, timer));
        }
    };

    let target = Rc::downgrade(surface);
    let lines = shown.clone();
    let marked = mark.clone();
    let hover = rest.clone();
    drop.connect_motion(move |t, x, y| {
        let Some(surface) = target.upgrade() else {
            return DragAction::empty();
        };
        let pos = egui::pos2(x as f32, y as f32);
        let payload = t
            .value()
            .and_then(|v| v.get::<String>().ok())
            .unwrap_or_default();
        let shown = lines.borrow();
        hover(
            sidebar::placed_at(&surface.context(), pos)
                .and_then(|(id, _)| shown.lines.get(id as usize)?.expand),
        );
        let aimed = aim(&surface, &shown, &payload, pos);
        marked.set(aimed.map(|(.., mark)| mark));
        surface.redraw();
        match aimed {
            None => DragAction::empty(),
            Some(_) if dragged_contacts(&payload).is_some() && !control_held(t) => DragAction::COPY,
            Some(_) => DragAction::MOVE,
        }
    });
    let target = Rc::downgrade(surface);
    let marked = mark.clone();
    let left = rest.clone();
    drop.connect_leave(move |_| {
        left(None);
        marked.set(None);
        if let Some(surface) = target.upgrade() {
            surface.redraw();
        }
    });
    let target = Rc::downgrade(surface);
    let lines = shown.clone();
    let marked = mark.clone();
    let input = sender.input_sender().clone();
    drop.connect_drop(move |t, value, x, y| {
        rest(None);
        marked.set(None);
        let Some((surface, payload)) = target.upgrade().zip(value.get::<String>().ok()) else {
            return false;
        };
        surface.redraw();
        let pos = egui::pos2(x as f32, y as f32);
        // Taken out first: what is sent may rebuild the model.
        let found = {
            let shown = lines.borrow();
            aim(&surface, &shown, &payload, pos).and_then(|(id, zone, _)| {
                let line = shown.lines.get(id as usize)?;
                Some((zone, line.clone()))
            })
        };
        let Some((zone, line)) = found else {
            return false;
        };
        if let Some(keys) = dragged_contacts(&payload) {
            let Some(on) = line.contacts else {
                return false;
            };
            let _ = input.send(SidebarInput::ContactTreeDrop {
                keys,
                on,
                moving: control_held(t),
            });
            return true;
        }
        match zone {
            FolderDrop::Before | FolderDrop::After => {
                let Some(((_, path, _), at)) = dragged_folder(&payload).zip(line.folder) else {
                    return false;
                };
                let _ = input.send(SidebarInput::ReorderFolder {
                    account_id: at.account,
                    path: path.to_string(),
                    target: at.folder.path.clone(),
                    after: zone == FolderDrop::After,
                });
                true
            }
            _ => line.drop.map(|drop| drop(payload)).is_some(),
        }
    });
    surface.area.add_controller(drop);
}

/// Picking a folder up, to move it or put it in another place.
fn wire_drag(surface: &Rc<Surface>, shown: &Rc<RefCell<Shown>>) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gtk::gdk::DragAction::MOVE);
    let held: Rc<RefCell<String>> = Default::default();

    let target = Rc::downgrade(surface);
    let lines = shown.clone();
    let taken = held.clone();
    drag.connect_prepare(move |_, x, y| {
        let surface = target.upgrade()?;
        let at = egui::pos2(x as f32, y as f32);
        // A press on the scroll bar drags that, not the row beside it.
        if at.x >= surface.area.width() as f32 - list::BAR {
            return None;
        }
        let id = sidebar::row_at(&surface.context(), at)?;
        let (payload, name) = lines.borrow().lines.get(id as usize)?.drag.clone()?;
        taken.replace(name);
        Some(gtk::gdk::ContentProvider::for_value(&payload.to_value()))
    });
    drag.connect_drag_begin(move |_, drag| {
        // The card a dragged message is drawn as, holding the folder's name.
        let card = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        card.add_css_class("message-drag-card");
        card.append(&gtk::Image::from_icon_name("folder-symbolic"));
        card.append(&gtk::Label::new(Some(&held.borrow())));
        gtk::DragIcon::for_drag(drag).set_child(Some(&card));
    });
    surface.area.add_controller(drag);
}

/// The rail's names, shown on hover, and what a long press does there: fold
/// what is under a row or an account, or show the status bar from Refresh.
fn wire_rail(surface: &Rc<Surface>, shown: &Rc<RefCell<Shown>>, sender: &ComponentSender<Sidebar>) {
    let target = Rc::downgrade(surface);
    let lines = shown.clone();
    surface.area.set_has_tooltip(true);
    surface
        .area
        .connect_query_tooltip(move |_, x, y, keyboard, tooltip| {
            let shown = lines.borrow();
            let Some(surface) = target.upgrade().filter(|_| shown.model.rail && !keyboard) else {
                return false;
            };
            let at = egui::pos2(x as f32, y as f32);
            let text = match sidebar::row_at(&surface.context(), at) {
                Some(sidebar::REFRESH) => i18n("Refresh or long-press for Status Bar"),
                Some(sidebar::COMPOSE) => i18n("New Message"),
                Some(id) => match shown.lines.get(id as usize) {
                    Some(line) => line.tip.clone(),
                    None => return false,
                },
                None => return false,
            };
            tooltip.set_text(Some(&text));
            true
        });

    let long = gtk::GestureLongPress::new();
    long.set_touch_only(false);
    long.set_propagation_phase(gtk::PropagationPhase::Capture);
    let target = Rc::downgrade(surface);
    let lines = shown.clone();
    let sender = sender.clone();
    long.connect_pressed(move |gesture, x, y| {
        let Some(surface) = target.upgrade().filter(|_| lines.borrow().model.rail) else {
            return;
        };
        let at = egui::pos2(x as f32, y as f32);
        let act: Option<Act> = match sidebar::row_at(&surface.context(), at) {
            Some(sidebar::REFRESH) => {
                let sender = sender.clone();
                Some(Rc::new(move || {
                    let _ = sender.output(SidebarOutput::StatusBarRequested);
                }))
            }
            Some(id) => lines
                .borrow()
                .lines
                .get(id as usize)
                .and_then(|line| line.fold.clone()),
            None => None,
        };
        if let Some(act) = act {
            // Claimed, so the release is not also a click.
            gesture.set_state(gtk::EventSequenceState::Claimed);
            act();
        }
    });
    surface.area.add_controller(long);
}

fn icon_of(kind: FolderKind) -> &'static str {
    match kind {
        FolderKind::Inbox => "inbox",
        FolderKind::Starred => "star",
        FolderKind::Sent => "send",
        FolderKind::Drafts => "pencil",
        FolderKind::Templates => "file-text",
        FolderKind::Snoozed => "clock",
        FolderKind::Archive => "archive",
        FolderKind::Junk => "warning",
        FolderKind::Trash => "delete",
        FolderKind::Custom => "folder",
    }
}

fn colour(hex: &str) -> Option<Color32> {
    Color32::from_hex(hex).ok()
}

/// What an account is called: its label, else its name, else its address.
fn account_name(section: &SectionData) -> String {
    let a = &section.account;
    if !a.label.trim().is_empty() && a.label != a.email {
        a.label.clone()
    } else if a.name.trim().is_empty() {
        a.email.clone()
    } else {
        a.name.clone()
    }
}

impl Sidebar {
    /// Shows the new sidebar where it can stand in for the GTK one, with what
    /// the GTK one holds now.
    pub(super) fn sync_nui(&self, classic: &gtk::Overlay, sender: &ComponentSender<Self>) {
        let Some(nui) = &self.nui else { return };
        let show = !self.sections.is_empty();
        classic.set_visible(!show);
        nui.widget().set_visible(show);
        if show {
            *nui.shown.borrow_mut() = self.nui_shown(sender);
            nui.surface.redraw();
        }
    }

    /// The sidebar from top to bottom, as `rebuild_normal` lays it out.
    fn nui_shown(&self, sender: &ComponentSender<Self>) -> Shown {
        use crate::config::SectionPlacement::{AboveAccounts, BelowAccounts};
        let mut out = Shown::default();
        out.model.bare = true;
        out.model.rail = self.collapsed;
        out.model.dots = self.rail_dots;
        out.model.busy = self.busy;
        out.model.offline = self.offline;

        let mut unified = Vec::new();
        if self.show_unified {
            unified.push(UnifiedRow::Kind(FolderKind::Inbox));
        }
        unified.extend(
            crate::config::unified_kinds_listed(self.unified_kinds)
                .into_iter()
                .map(UnifiedRow::Kind),
        );
        if !self.smart_folders.is_empty() {
            unified.push(UnifiedRow::Smart);
        }
        for row in unified {
            self.nui_unified(&mut out, row, sender);
        }

        if self.outbox_count > 0 {
            out.row(
                Row {
                    name: i18n("Outbox"),
                    icon: "upload",
                    count: self.outbox_count as usize,
                    chosen: self.selected == Sel::Outbox,
                    ..Row::default()
                },
                Line {
                    choose: Some(send(sender, || SidebarInput::OutboxRowSelected)),
                    ..Line::default()
                },
            );
        }

        for row in self.placed_rows(AboveAccounts) {
            self.nui_unified(&mut out, row, sender);
        }
        if self.show_accounts && !self.focus_hide_accounts {
            for section in &self.sections {
                out.gap();
                self.nui_account(&mut out, section, sender);
            }
        }
        let below = self.placed_rows(BelowAccounts);
        if !below.is_empty() {
            out.gap();
        }
        for row in below {
            self.nui_unified(&mut out, row, sender);
        }

        if self.contacts_in_footer() {
            let go = sender.clone();
            out.place(
                Row {
                    name: i18n("Contacts"),
                    icon: "users",
                    chosen: self.selected == Sel::Contacts,
                    ..Row::default()
                },
                Line {
                    choose: Some(send(sender, || SidebarInput::ContactsRowClicked)),
                    menu: crate::ui::contacts_browser::gnome_contacts_available().then(
                        move || -> Menu {
                            Rc::new(move |anchor, x, y| {
                                let go = go.clone();
                                show_context_menu(
                                    anchor,
                                    x,
                                    y,
                                    vec![vec![MenuEntry::new(
                                        i18n("Open GNOME Contacts"),
                                        move || {
                                            let _ = go.output(SidebarOutput::OpenGnomeContacts);
                                        },
                                    )
                                    .icon("ndl-external-link-symbolic")]],
                                );
                            })
                        },
                    ),
                    ..Line::default()
                },
            );
        }
        if self.show_attachments {
            out.place(
                Row {
                    name: i18n("Attachments"),
                    icon: "attach",
                    chosen: self.selected == Sel::Attachments,
                    ..Row::default()
                },
                Line {
                    choose: Some(send(sender, || SidebarInput::AttachmentsRowSelected)),
                    ..Line::default()
                },
            );
        }
        out
    }

    fn count(&self, n: u32) -> usize {
        if self.unread_counts {
            n as usize
        } else {
            0
        }
    }

    /// Whether a folder's unread mail is drawn as new (#343).
    fn is_new(&self, account_id: u32, folder_id: u32) -> bool {
        self.fresh
            .as_ref()
            .is_none_or(|f| f.contains(&(account_id, folder_id)))
    }

    fn nui_section(&self, account_id: u32) -> Option<&SectionData> {
        self.sections.iter().find(|s| s.account.id == account_id)
    }

    /// The unread count of a folder, as the sections hold it now.
    fn unread_of(&self, account_id: u32, folder_id: u32) -> u32 {
        self.nui_section(account_id)
            .and_then(|s| s.folders.iter().find(|f| f.id == folder_id))
            .map_or(0, |f| f.unread)
    }

    /// One row of the unified section, and what is under it while open.
    fn nui_unified(&self, out: &mut Shown, row: UnifiedRow, sender: &ComponentSender<Self>) {
        let open = self.row_shown_open(row);
        let unread = self.row_unread(row);
        let (icon, chosen) = match row {
            UnifiedRow::Kind(kind @ FolderKind::Inbox) => {
                (icon_of(kind), self.selected == Sel::Unified)
            }
            UnifiedRow::Kind(kind) => (icon_of(kind), self.selected == Sel::UnifiedKind(kind)),
            UnifiedRow::Favorites => ("bookmark", self.selected == Sel::UnifiedFavorites),
            UnifiedRow::Filtered => ("filter", self.selected == Sel::UnifiedFiltered),
            UnifiedRow::Tags => ("tag", self.selected == Sel::UnifiedTags),
            UnifiedRow::Smart => ("search", false),
            UnifiedRow::Contacts => ("users", self.selected == Sel::Contacts),
        };
        let items = unified_menu_items(row);
        out.row(
            Row {
                name: row_title(row),
                icon,
                count: if !open && self.chip_shown(row) {
                    self.count(unread)
                } else {
                    0
                },
                fresh: row != UnifiedRow::Kind(FolderKind::Drafts),
                chosen,
                folds: Some(open),
                ..Row::default()
            },
            Line {
                choose: Some(send(sender, move || select_msg(row))),
                fold: Some(send(sender, move || toggle_msg(row))),
                menu: (!items.is_empty()).then(|| menu(sender, items)),
                ..Line::default()
            },
        );
        if !open {
            return;
        }
        match row {
            UnifiedRow::Kind(kind) => {
                let refs = if kind == FolderKind::Inbox {
                    Some(&self.unified_inboxes)
                } else {
                    self.kind_widgets.get(&row).map(|w| &w.rows)
                };
                for (i, r) in refs.into_iter().flatten().enumerate() {
                    let Some(section) = self.nui_section(r.account_id) else {
                        continue;
                    };
                    let unread = self.unread_of(r.account_id, r.folder_id);
                    let chosen = if kind == FolderKind::Inbox {
                        self.selected == Sel::UnifiedInbox(r.account_id)
                    } else {
                        self.selected == Sel::UnifiedKindRow(kind, r.account_id)
                    };
                    let index = i as i32;
                    out.row(
                        Row {
                            name: section.account.label.clone(),
                            icon: icon_of(kind),
                            count: if kind == FolderKind::Sent {
                                0
                            } else {
                                self.count(unread)
                            },
                            fresh: kind != FolderKind::Drafts
                                && self.is_new(r.account_id, r.folder_id),
                            chosen,
                            depth: 1,
                            colour: colour(&section.color),
                            ..Row::default()
                        },
                        Line {
                            choose: Some(send(sender, move || {
                                if kind == FolderKind::Inbox {
                                    SidebarInput::UnifiedInboxRowSelected(index)
                                } else {
                                    SidebarInput::KindSubRowSelected { kind, index }
                                }
                            })),
                            menu: Some(menu(sender, inbox_menu_items(kind, r))),
                            drop: (!r.path.is_empty())
                                .then(|| dropped(sender, r.account_id, r.path.clone())),
                            ..Line::default()
                        },
                    );
                }
            }
            UnifiedRow::Favorites => {
                let nests: HashSet<u32> = self
                    .sections
                    .iter()
                    .filter(|s| s.hierarchy.nests())
                    .map(|s| s.account.id)
                    .collect();
                for (i, r) in self.favorite_folders.iter().enumerate() {
                    let Some(section) = self.nui_section(r.account_id) else {
                        continue;
                    };
                    let filtered = self
                        .unified_folders
                        .iter()
                        .any(|u| u.account_id == r.account_id && u.folder.path == r.folder.path);
                    let items = folder_menu_items(
                        r.account_id,
                        &r.folder,
                        filtered,
                        true,
                        true,
                        nests.contains(&r.account_id),
                    );
                    let index = i as i32;
                    out.row(
                        Row {
                            name: r.folder.name.clone(),
                            icon: icon_of(r.folder.kind),
                            count: if r.folder.kind == FolderKind::Sent {
                                0
                            } else {
                                self.count(r.folder.unread)
                            },
                            fresh: self.is_new(r.account_id, r.folder.id),
                            chosen: self.selected
                                == Sel::Favorite(r.account_id, r.folder.path.clone()),
                            depth: 1,
                            colour: colour(&section.color),
                            ..Row::default()
                        },
                        Line {
                            choose: Some(send(sender, move || {
                                SidebarInput::FavoriteRowSelected(index)
                            })),
                            menu: Some(menu(sender, items)),
                            drop: Some(dropped(sender, r.account_id, r.folder.path.clone())),
                            ..Line::default()
                        },
                    );
                }
            }
            UnifiedRow::Filtered => {
                let refs = self.filtered_rows.get(&Slot::Unified);
                for (i, r) in refs.into_iter().flatten().enumerate() {
                    let Some(section) = self.nui_section(r.account_id) else {
                        continue;
                    };
                    let index = i as i32;
                    out.row(
                        Row {
                            name: r.folder.name.clone(),
                            icon: "filter",
                            count: self.count(r.folder.unread),
                            fresh: self.is_new(r.account_id, r.folder.id),
                            chosen: self.selected
                                == Sel::UnifiedFolder(r.account_id, r.folder.path.clone()),
                            depth: 1,
                            colour: colour(&section.color),
                            ..Row::default()
                        },
                        Line {
                            choose: Some(send(sender, move || SidebarInput::FilteredRowSelected {
                                slot: Slot::Unified,
                                index,
                            })),
                            drop: Some(dropped(sender, r.account_id, r.folder.path.clone())),
                            ..Line::default()
                        },
                    );
                }
            }
            UnifiedRow::Smart => {
                for (i, (id, name)) in self.smart_folders.iter().enumerate() {
                    let index = i as i32;
                    out.row(
                        Row {
                            name: name.clone(),
                            icon: "search",
                            count: self.count(self.smart_unread.get(id).copied().unwrap_or(0)),
                            fresh: true,
                            chosen: self.selected == Sel::Smart(id.clone()),
                            depth: 1,
                            ..Row::default()
                        },
                        Line {
                            choose: Some(send(sender, move || {
                                SidebarInput::SmartRowSelected(index)
                            })),
                            ..Line::default()
                        },
                    );
                }
            }
            UnifiedRow::Tags => self.nui_tags(out, Slot::Unified, sender),
            UnifiedRow::Contacts => {
                let tree = self.tree_rows.borrow();
                for ((scope, _), node) in tree.iter().zip(&self.contact_layout) {
                    if node.under.iter().any(|k| self.contacts_folded.contains(k)) {
                        continue;
                    }
                    let said = &node.label;
                    let menu = said.menu.clone().map(|sections| -> Menu {
                        Rc::new(move |anchor, x, y| show_context_menu(anchor, x, y, sections()))
                    });
                    let contacts = said.drop_on.clone();
                    let chosen = self.selected == Sel::ContactScope(scope.clone());
                    let scope = scope.clone();
                    let fold = said.fold.clone();
                    out.row(
                        Row {
                            name: said.name.clone(),
                            icon: "users",
                            count: said.count.unwrap_or(0),
                            chosen,
                            depth: 1 + said.depth.max(0) as usize,
                            folds: fold.as_ref().map(|k| !self.contacts_folded.contains(k)),
                            ..Row::default()
                        },
                        Line {
                            choose: Some(send(sender, move || {
                                SidebarInput::ContactTreeSelected(scope.clone())
                            })),
                            fold: fold.map(|key| {
                                send(sender, move || SidebarInput::ToggleContactNode(key.clone()))
                            }),
                            menu,
                            contacts,
                            ..Line::default()
                        },
                    );
                }
            }
        }
    }

    fn nui_tags(&self, out: &mut Shown, slot: Slot, sender: &ComponentSender<Self>) {
        for (i, tag) in self.tags.iter().enumerate() {
            let index = i as i32;
            out.row(
                Row {
                    name: tag.name.clone(),
                    icon: "tag",
                    chosen: self.selected == Sel::Tag(slot.account(), tag.keyword.clone()),
                    depth: 1,
                    colour: colour(&tag.color),
                    ..Row::default()
                },
                Line {
                    choose: Some(send(sender, move || SidebarInput::TagRowSelected {
                        slot,
                        index,
                    })),
                    menu: Some(menu(
                        sender,
                        vec![(
                            i18n_noop("Edit Tag…"),
                            CtxAction::EditTag(tag.keyword.clone()),
                        )],
                    )),
                    ..Line::default()
                },
            );
        }
    }

    /// One account: its header, main folders, tags, its own folders and the
    /// button that adds one.
    fn nui_account(&self, out: &mut Shown, section: &SectionData, sender: &ComponentSender<Self>) {
        let id = section.account.id;
        let folded = self.account_shown_folded(section);
        let inbox_id = section
            .folders
            .iter()
            .find(|f| f.kind == FolderKind::Inbox)
            .map(|f| f.id);
        let items = account_menu_items(
            id,
            inbox_id,
            !section.folder_order.is_empty(),
            section.hierarchy.top_level,
        );
        // In the rail the avatar stands for the folded inbox: a click opens
        // it, unless clicks fold, and then a long press does nothing more.
        let choose = if self.collapsed && !self.account_click_folds {
            send(sender, move || SidebarInput::RailAvatarClicked(id))
        } else {
            send(sender, move || SidebarInput::ToggleCollapseLocal(id))
        };
        let tip = if self.account_click_folds {
            account_name(section)
        } else {
            format!(
                "{}\n{}",
                account_name(section),
                i18n("Long-press to expand or collapse")
            )
        };
        let line = out.line(Line {
            choose: Some(choose),
            fold: Some(send(sender, move || SidebarInput::ToggleCollapseLocal(id))),
            menu: Some(menu(sender, items)),
            expand: folded.then_some(id),
            tip,
            ..Line::default()
        });
        let unread = if folded {
            inbox_id.map_or(0, |inbox| self.count(self.unread_of(id, inbox)))
        } else {
            0
        };
        // Folded, the rail still shows where the list came from.
        let chosen = self.collapsed
            && folded
            && matches!(&self.selected, Sel::Folder(a, _) | Sel::AccountFiltered(a, _) if *a == id);
        // Its own Gravatar, picture or emoji, as the classic header shows.
        let email = &section.account.email;
        let picture = account_gravatar(email).or_else(|| {
            let path = section.avatar.as_ref()?;
            crate::ui::initials::avatar_texture(path)
        });
        let emoji = section.emoji.as_deref().filter(|e| !e.is_empty());
        let face = match (&picture, emoji) {
            (None, Some(emoji)) => Face::Emoji(
                emoji.to_string(),
                colour(&section.color).unwrap_or(Color32::GRAY),
            ),
            _ => Face::Initials,
        };
        if let Some(texture) = picture {
            let at = out.model.entries.len();
            out.faces.push((at, format!("account:{email}"), texture));
        }
        out.model.entries.push(Entry::Account {
            face,
            id: line,
            name: account_name(section),
            address: if section.account.is_local() {
                String::new()
            } else {
                section.account.email.clone()
            },
            open: !folded,
            colour: colour(&section.color),
            unread,
            chosen,
        });
        if folded {
            return;
        }

        let h = &section.hierarchy;
        let nest = nests_in_inbox(&section.folders, h);
        let main: Vec<&Folder> = section
            .folders
            .iter()
            .filter(|f| is_main_row(f, nest, h))
            .collect();
        let own: Vec<&Folder> = section
            .folders
            .iter()
            .filter(|f| !is_main_row(f, nest, h))
            .collect();
        let inside: Vec<&Folder> = main
            .iter()
            .copied()
            .filter(|f| f.kind == FolderKind::Custom)
            .collect();
        let shut = self.tree_collapsed.get(&id).cloned().unwrap_or_default();
        let paths = |folders: &[&Folder]| -> Rc<Vec<String>> {
            Rc::new(folders.iter().map(|f| f.path.clone()).collect())
        };
        let (main_parents, own_parents) = (paths(&inside), paths(&own));

        for (i, folder) in main.iter().enumerate() {
            let nested = folder.kind == FolderKind::Custom;
            if nested && hidden_by_collapse(&folder.path, &shut, h) {
                continue;
            }
            let parent = nest
                && match folder.kind {
                    FolderKind::Inbox => !inside.is_empty(),
                    FolderKind::Custom => inside
                        .iter()
                        .any(|g| path_is_under(&g.path, &folder.path, h)),
                    _ => false,
                };
            let depth = if nested {
                folder_depth(folder, &inside, h) + 1
            } else {
                0
            };
            let folds = parent.then(|| !shut.contains(&folder.path));
            let drag = if nested {
                Some("buzon-folder")
            } else {
                (main.len() > 1).then_some("buzon-folder-main")
            };
            let place = Place {
                index: i,
                depth,
                folds,
                drag,
                parents: &main_parents,
            };
            self.nui_folder(out, section, folder, place, sender);
        }

        if !self.tags.is_empty() {
            let open = self.tags_open(Slot::Account(id));
            out.group(
                i18n("Tags"),
                open,
                "tag",
                Line {
                    fold: Some(send(sender, move || {
                        SidebarInput::ToggleTagsExpand(Slot::Account(id))
                    })),
                    ..Line::default()
                },
            );
            if open {
                self.nui_tags(out, Slot::Account(id), sender);
            }
        }

        if !own.is_empty() {
            let len = own.len().to_string();
            let name = if section.gmail {
                i18n_f("Labels ({len})", &[("len", &len)])
            } else {
                i18n_f("Folders ({len})", &[("len", &len)])
            };
            let sort = section.clone();
            let cs = sender.clone();
            out.group(
                name,
                section.custom_expanded,
                if section.gmail { "tag" } else { "folder" },
                Line {
                    fold: Some(send(sender, move || {
                        SidebarInput::ToggleCustomFoldersLocal(id)
                    })),
                    menu: Some(Rc::new(move |anchor, x, y| {
                        show_context_menu_with_header(
                            anchor,
                            x,
                            y,
                            Some(i18n("Sort Folders").as_str()),
                            folder_sort_menu(&sort, &cs),
                        );
                    })),
                    drop: Some(dropped(sender, id, String::new())),
                    refuses_mail: true,
                    ..Line::default()
                },
            );
            if section.custom_expanded {
                for (i, folder) in own.iter().enumerate() {
                    if hidden_by_collapse(&folder.path, &shut, h) {
                        continue;
                    }
                    let parent = own.iter().any(|g| path_is_under(&g.path, &folder.path, h));
                    let folds = parent.then(|| !shut.contains(&folder.path));
                    let depth = folder_depth(folder, &own, h);
                    let place = Place {
                        index: main.len() + i,
                        depth,
                        folds,
                        drag: Some("buzon-folder"),
                        parents: &own_parents,
                    };
                    self.nui_folder(out, section, folder, place, sender);
                }
            }
        }

        if h.top_level {
            let cs = sender.clone();
            out.row(
                Row {
                    name: i18n("Add Folder"),
                    icon: "folder-plus",
                    ..Row::default()
                },
                Line {
                    choose: Some(Rc::new(move || {
                        let _ = cs.output(SidebarOutput::Context(CtxAction::NewFolder {
                            account_id: id,
                            parent: String::new(),
                        }));
                    })),
                    ..Line::default()
                },
            );
        }
    }

    /// A folder of an account.
    fn nui_folder(
        &self,
        out: &mut Shown,
        section: &SectionData,
        folder: &Folder,
        place: Place,
        sender: &ComponentSender<Self>,
    ) {
        let Place {
            index,
            depth,
            folds,
            drag,
            parents,
        } = place;
        let id = section.account.id;
        let index = index as i32;
        let filtered = section.filtered.iter().any(|f| f.id == folder.id);
        let icon = if filtered {
            "filter"
        } else if section.gmail && folder.kind == FolderKind::Custom {
            "tag"
        } else {
            icon_of(folder.kind)
        };
        let items = folder_menu_items(
            id,
            folder,
            section.filtered.iter().any(|f| f.path == folder.path),
            section.has_filters,
            self.favorite_paths(id).contains(&folder.path),
            section.hierarchy.nests(),
        );
        let path = folder.path.clone();
        out.row(
            Row {
                name: folder.name.clone(),
                icon,
                count: if folder.kind == FolderKind::Sent {
                    0
                } else {
                    self.count(folder.unread)
                },
                fresh: folder.kind != FolderKind::Drafts && self.is_new(id, folder.id),
                chosen: self.selected == Sel::Folder(id, folder.path.clone())
                    || self.selected == Sel::AccountFiltered(id, folder.path.clone()),
                depth,
                folds,
                ..Row::default()
            },
            Line {
                choose: Some(send(sender, move || SidebarInput::FolderRowSelected {
                    account_id: id,
                    index,
                })),
                fold: folds.is_some().then(|| {
                    send(sender, move || SidebarInput::ToggleFolderNode {
                        account_id: id,
                        path: path.clone(),
                    })
                }),
                menu: Some(menu(sender, items)),
                drop: Some(dropped(sender, id, folder.path.clone())),
                drag: drag.map(|kind| {
                    let payload = format!("{kind}\t{id}\t{}", folder.path);
                    (payload, folder.name.clone())
                }),
                folder: Some(Rc::new(FolderAt {
                    account: id,
                    folder: folder.clone(),
                    parents: parents.clone(),
                    hierarchy: section.hierarchy.clone(),
                    depth,
                })),
                ..Line::default()
            },
        );
    }
}

/// Where a folder's row stands.
struct Place<'a> {
    /// Its place in the section's folders, which is what picking it says.
    index: usize,
    depth: usize,
    folds: Option<bool>,
    /// What kind of folder drag it starts, when it can be picked up.
    drag: Option<&'static str>,
    /// The folders its list can nest others under.
    parents: &'a Rc<Vec<String>>,
}

/// Sends the sidebar what `message` makes.
fn send(sender: &ComponentSender<Sidebar>, message: impl Fn() -> SidebarInput + 'static) -> Act {
    let sender = sender.input_sender().clone();
    Rc::new(move || {
        let _ = sender.send(message());
    })
}

fn menu(sender: &ComponentSender<Sidebar>, items: Vec<(&'static str, CtxAction)>) -> Menu {
    let sender = sender.clone();
    Rc::new(move |anchor, x, y| show_sidebar_menu(anchor, x, y, items.clone(), &sender))
}

fn dropped(sender: &ComponentSender<Sidebar>, account_id: u32, path: String) -> Drop {
    let sender = sender.input_sender().clone();
    Rc::new(move |payload| {
        let _ = sender.send(SidebarInput::DropOnFolder {
            account_id,
            path: path.clone(),
            payload,
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_folder_kind_has_an_icon() {
        for kind in [
            FolderKind::Inbox,
            FolderKind::Starred,
            FolderKind::Sent,
            FolderKind::Drafts,
            FolderKind::Templates,
            FolderKind::Snoozed,
            FolderKind::Archive,
            FolderKind::Junk,
            FolderKind::Trash,
            FolderKind::Custom,
        ] {
            assert!(buzon_nui::has_icon(icon_of(kind)), "{kind:?}");
        }
    }
}
