// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The sidebar: it sits straight on the window, so the sheet beside it is where
//! the eye goes.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Role, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::list::Face;
use crate::look::Look;
use crate::widgets::{avatar, avatar_in, icon, icon_button, pill, text, text_right};
use crate::Icon;

pub const WIDTH: f32 = 236.0;
const ROW: f32 = 32.0;

mod rail;

/// What [`row_at`] answers for the rail's refresh and new-message buttons.
pub const REFRESH: u64 = u64::MAX;
pub const COMPOSE: u64 = u64::MAX - 1;

/// A line of the sidebar.
pub enum Entry {
    /// A folder or a view. `depth` indents it under an account.
    Row(Row),
    /// The name of a group, which can be folded.
    Group {
        id: u64,
        name: String,
        open: bool,
        /// What stands for it in the rail.
        icon: Icon,
    },
    /// An account, above its folders.
    Account {
        id: u64,
        name: String,
        address: String,
        open: bool,
        /// The account's own colour, for its initials.
        colour: Option<Color32>,
        /// A picture or an emoji of its own, in place of the initials.
        face: Face,
        /// New mail in its inbox while it is folded away.
        unread: usize,
        /// The list shows one of its folders, folded out of sight.
        chosen: bool,
    },
    Gap,
}

#[derive(Default)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub icon: Icon,
    pub count: usize,
    /// The count is of new mail, not of drafts or of what is kept there.
    pub fresh: bool,
    pub chosen: bool,
    pub depth: usize,
    /// For a tag, its colour in place of the icon's.
    pub colour: Option<Color32>,
    /// It has rows under it: `Some(open)`.
    pub folds: Option<bool>,
}

#[derive(Default)]
pub struct Model {
    pub entries: Vec<Entry>,
    /// Contacts and attachments, kept at the bottom.
    pub places: Vec<Row>,
    /// The window has its own refresh button and menu above, so leave them out.
    pub bare: bool,
    /// Where something dragged over the sidebar would land.
    pub mark: Option<Mark>,
    /// Folded to a column of icons.
    pub rail: bool,
    /// The rail marks unread mail with a dot rather than a number.
    pub dots: bool,
    /// Mail is being fetched; the rail's refresh button turns.
    pub busy: bool,
    /// The network is down.
    pub offline: bool,
}

/// Where a drop would land.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    /// Into the row.
    Into(u64),
    /// In a gap, at `y`, indented `depth` levels.
    Line { y: f32, depth: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Choose(u64),
    Fold(u64),
    /// Its menu was asked for, at this point of the view.
    Context(u64, f32, f32),
    Refresh,
    Menu,
    Compose,
    ComposeFromTemplate,
}

/// The id of the row or group drawn at `pos` in the last frame, for what is
/// dragged onto the sidebar from outside the view.
pub fn row_at(ctx: &egui::Context, pos: Pos2) -> Option<u64> {
    ctx.data(|d| {
        d.get_temp::<Vec<(u64, Rect)>>(placed())
            .and_then(|rows| rows.into_iter().find(|(_, r)| r.contains(pos)))
    })
    .map(|(id, _)| id)
}

/// The row under `pos` in the last frame, and where it was drawn.
pub fn placed_at(ctx: &egui::Context, pos: Pos2) -> Option<(u64, Rect)> {
    ctx.data(|d| {
        d.get_temp::<Vec<(u64, Rect)>>(placed())
            .and_then(|rows| rows.into_iter().find(|(_, r)| r.contains(pos)))
    })
}

/// Where row `id` was drawn in the last frame.
pub fn rect_of(ctx: &egui::Context, id: u64) -> Option<Rect> {
    ctx.data(|d| {
        d.get_temp::<Vec<(u64, Rect)>>(placed())
            .and_then(|rows| rows.into_iter().find(|(row, _)| *row == id))
    })
    .map(|(_, r)| r)
}

fn placed() -> Id {
    Id::unique("buzon-sidebar-rows")
}

/// Notes where `id` was drawn, as much of it as can be seen.
fn note(ui: &Ui, id: u64, rect: Rect) {
    let seen = rect.intersect(ui.clip_rect());
    ui.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<(u64, Rect)>>(placed())
            .push((id, seen));
    });
}

pub fn show(ui: &mut Ui, look: &Look, model: &Model, actions: &mut Vec<Action>) {
    ui.data_mut(|d| d.insert_temp(placed(), Vec::<(u64, Rect)>::new()));
    if model.rail {
        rail::show(ui, look, model, actions);
        return;
    }
    let area = ui.max_rect();
    let (left, right) = (area.left() + 10.0, area.right() - 10.0);

    let top = if model.bare {
        area.top() + 10.0
    } else {
        head(ui, look, area, actions);
        area.top() + 52.0
    };

    // Writing is the one thing the sidebar asks for.
    let new = Rect::from_min_max(pos2(left, top), pos2(right - 40.0, top + 40.0));
    let write = pill(ui, look, new, Some("mail"), &i18n("New Message"), true);
    if write.clicked() {
        actions.push(Action::Compose);
    }
    // As on the GTK row, the other button starts from a template.
    let mut template = write.secondary_clicked();
    let more = egui::pos2(right - 17.0, new.center().y);
    ui.painter().circle_filled(more, 17.0, look.paper);
    template |= icon_button(
        ui,
        look,
        more,
        "chevron-down",
        &i18n("New Message from Template…"),
        false,
    )
    .clicked();
    if template {
        actions.push(Action::ComposeFromTemplate);
    }

    let foot = model.places.len() as f32 * ROW + 16.0;
    let list = Rect::from_min_max(
        pos2(left, new.bottom() + 14.0),
        pos2(right, area.bottom() - foot),
    );
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        ui.set_clip_rect(list);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for entry in &model.entries {
                match entry {
                    Entry::Row(row) => draw_row(ui, look, row, actions),
                    Entry::Gap => {
                        ui.add_space(12.0);
                    }
                    Entry::Group { id, name, open, .. } => {
                        group(ui, look, *id, name, *open, actions);
                    }
                    Entry::Account {
                        id,
                        name,
                        address,
                        open,
                        colour,
                        face,
                        unread,
                        ..
                    } => account(
                        ui,
                        look,
                        (*id, *colour),
                        face,
                        name,
                        address,
                        (*open, *unread),
                        actions,
                    ),
                }
            }
            if let Some(mark) = model.mark {
                mark_drop(ui, look, mark);
            }
        });
    });

    let top = area.bottom() - foot + 6.0;
    ui.painter().hline(
        left + 8.0..=right - 8.0,
        top,
        Stroke::new(1.0, look.line.lerp_to_gamma(look.ink, 0.08)),
    );
    ui.scope_builder(
        UiBuilder::new().max_rect(Rect::from_min_max(
            pos2(left, top + 5.0),
            pos2(right, area.bottom()),
        )),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in &model.places {
                draw_row(ui, look, row, actions);
            }
        },
    );
}

/// Outlines the row, or draws the gap, a drop would go to.
fn mark_drop(ui: &Ui, look: &Look, mark: Mark) {
    match mark {
        Mark::Into(id) => {
            if let Some(rect) = rect_of(ui.ctx(), id) {
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(16),
                    Stroke::new(2.0, look.accent),
                    StrokeKind::Inside,
                );
            }
        }
        Mark::Line { y, depth } => {
            let area = ui.max_rect();
            let from = area.left() + 18.0 + depth as f32 * 18.0;
            ui.painter()
                .hline(from..=area.right() - 8.0, y, Stroke::new(2.0, look.accent));
        }
    }
}

/// Refresh, the name, the menu.
fn head(ui: &mut Ui, look: &Look, area: Rect, actions: &mut Vec<Action>) {
    let (left, right) = (area.left() + 10.0, area.right() - 10.0);
    let y = area.top() + 24.0;
    if icon_button(
        ui,
        look,
        pos2(left + 17.0, y),
        "refresh",
        &i18n("Refresh"),
        false,
    )
    .clicked()
    {
        actions.push(Action::Refresh);
    }
    text(
        ui,
        pos2(left + 44.0, y),
        "Buzón",
        look.strong(17.0),
        look.ink,
        120.0,
    );
    if icon_button(
        ui,
        look,
        pos2(right - 17.0, y),
        "menu",
        &i18n("Main menu"),
        false,
    )
    .clicked()
    {
        actions.push(Action::Menu);
    }
}

/// Asks for the menu of `id` when it was clicked with the other button.
fn menu_of(response: &egui::Response, id: u64, actions: &mut Vec<Action>) {
    if response.secondary_clicked() {
        if let Some(at) = response.interact_pointer_pos() {
            actions.push(Action::Context(id, at.x, at.y));
        }
    }
}

fn draw_row(ui: &mut Ui, look: &Look, row: &Row, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, row.chosen, row.name.clone()));
    note(ui, row.id, rect);
    let radius = CornerRadius::same(16);
    let painter = ui.painter();
    if row.chosen {
        painter.rect_filled(rect, radius, look.paper);
    } else if response.hovered() {
        painter.rect_filled(rect, radius, look.window.lerp_to_gamma(look.ink, 0.06));
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(2.0, look.accent),
            StrokeKind::Inside,
        );
    }
    let x = rect.left() + 18.0 + row.depth as f32 * 18.0;
    let y = rect.center().y;
    match row.colour {
        Some(colour) => {
            painter.circle_filled(pos2(x, y), 4.5, colour);
        }
        None => {
            let ink = if row.chosen { look.accent } else { look.quiet };
            icon(painter, pos2(x, y), 16.0, row.icon, ink);
        }
    }
    let mut end = rect.right() - 12.0;
    let mut chevron_at = None;
    if let Some(open) = row.folds {
        let chevron = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        icon(painter, pos2(end - 4.0, y), 12.0, chevron, look.faint);
        chevron_at = Some(Rect::from_center_size(pos2(end - 4.0, y), vec2(24.0, ROW)));
        end -= 18.0;
    }
    if row.count > 0 {
        let (font, ink) = if row.fresh {
            (look.strong(12.0), look.accent)
        } else {
            (look.regular(12.0), look.quiet)
        };
        end -= text_right(ui, pos2(end, y), &row.count.to_string(), font, ink) + 8.0;
    }
    let font = if row.chosen {
        look.medium(13.5)
    } else {
        look.regular(13.5)
    };
    text(
        ui,
        pos2(x + 17.0, y),
        &row.name,
        font,
        look.ink,
        end - x - 17.0,
    );
    menu_of(&response, row.id, actions);
    // Added after the row, so a click on the chevron is the chevron's.
    let fold = chevron_at.map(|at| {
        let id = ui.scope_id().with(("fold", row.id));
        ui.interact(at, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
    });
    if fold.is_some_and(|f| f.clicked()) {
        actions.push(Action::Fold(row.id));
    } else if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Choose(row.id));
    }
}

fn group(ui: &mut Ui, look: &Look, id: u64, name: &str, open: bool, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    note(ui, id, rect);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, name.to_owned()));
    let y = rect.center().y;
    let width = text(
        ui,
        pos2(rect.left() + 12.0, y),
        name,
        look.medium(12.0),
        look.quiet,
        rect.width() - 40.0,
    );
    let chevron = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    icon(
        ui.painter(),
        pos2(rect.left() + 22.0 + width, y),
        11.0,
        chevron,
        look.faint,
    );
    menu_of(&response, id, actions);
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Fold(id));
    }
}

#[allow(clippy::too_many_arguments)]
fn account(
    ui: &mut Ui,
    look: &Look,
    (id, colour): (u64, Option<Color32>),
    own: &Face,
    name: &str,
    address: &str,
    (open, unread): (bool, usize),
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, name.to_owned()));
    note(ui, id, rect);
    let y = rect.center().y;
    let face = pos2(rect.left() + 18.0, y);
    let disc = Rect::from_center_size(face, vec2(24.0, 24.0));
    match (own, colour) {
        (Face::Picture(picture), _) => {
            egui::Image::from_texture(picture)
                .corner_radius(CornerRadius::same(12))
                .paint_at(ui, disc);
        }
        (Face::Emoji(emoji, fill), _) => {
            avatar_in(ui, look, face, 12.0, "", *fill);
            ui.painter().text(
                face,
                Align2::CENTER_CENTER,
                emoji,
                look.regular(13.0),
                Color32::WHITE,
            );
        }
        (_, Some(colour)) => avatar_in(ui, look, face, 12.0, name, colour),
        _ => avatar(ui, look, face, 12.0, name),
    }
    let mut width = rect.width() - 62.0;
    if unread > 0 {
        let count = text_right(
            ui,
            pos2(rect.right() - 30.0, y),
            &unread.to_string(),
            look.strong(12.0),
            look.accent,
        );
        width -= count + 6.0;
    }
    text(
        ui,
        pos2(rect.left() + 36.0, y - 8.0),
        name,
        look.medium(13.0),
        look.ink,
        width,
    );
    text(
        ui,
        pos2(rect.left() + 36.0, y + 8.0),
        address,
        look.regular(11.5),
        look.quiet,
        width,
    );
    let chevron = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    icon(
        ui.painter(),
        pos2(rect.right() - 16.0, y),
        12.0,
        chevron,
        look.faint,
    );
    menu_of(&response, id, actions);
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Fold(id));
    }
}
