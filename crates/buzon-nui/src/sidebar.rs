// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The sidebar: it sits straight on the window, so the sheet beside it is where
//! the eye goes.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{avatar, icon, icon_button, pill, text, text_right};
use crate::Icon;

pub const WIDTH: f32 = 236.0;
const ROW: f32 = 32.0;

/// A line of the sidebar.
pub enum Entry {
    /// A folder or a view. `depth` indents it under an account.
    Row(Row),
    /// The name of a group, which can be folded.
    Group {
        id: u64,
        name: String,
        open: bool,
    },
    /// An account, above its folders.
    Account {
        id: u64,
        name: String,
        address: String,
        open: bool,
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Choose(u64),
    Fold(u64),
    Refresh,
    Menu,
    Compose,
    ComposeFromTemplate,
}

pub fn show(ui: &mut Ui, look: &Look, model: &Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    let (left, right) = (area.left() + 10.0, area.right() - 10.0);

    // Refresh, the name, the menu.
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

    // Writing is the one thing the sidebar asks for.
    let new = Rect::from_min_max(pos2(left, y + 28.0), pos2(right - 40.0, y + 68.0));
    if pill(ui, look, new, Some("mail"), &i18n("New Message"), true).clicked() {
        actions.push(Action::Compose);
    }
    let more = egui::pos2(right - 17.0, new.center().y);
    ui.painter().circle_filled(more, 17.0, look.paper);
    if icon_button(
        ui,
        look,
        more,
        "chevron-down",
        &i18n("New Message from Template…"),
        false,
    )
    .clicked()
    {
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
                    Entry::Group { id, name, open } => {
                        group(ui, look, *id, name, *open, actions);
                    }
                    Entry::Account {
                        id,
                        name,
                        address,
                        open,
                    } => account(ui, look, *id, name, address, *open, actions),
                }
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

fn draw_row(ui: &mut Ui, look: &Look, row: &Row, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, row.chosen, row.name.clone()));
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
    if let Some(open) = row.folds {
        let chevron = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        icon(painter, pos2(end - 4.0, y), 12.0, chevron, look.faint);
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
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Choose(row.id));
    }
}

fn group(ui: &mut Ui, look: &Look, id: u64, name: &str, open: bool, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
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
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Fold(id));
    }
}

fn account(
    ui: &mut Ui,
    look: &Look,
    id: u64,
    name: &str,
    address: &str,
    open: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, open, name.to_owned()));
    let y = rect.center().y;
    avatar(ui, look, pos2(rect.left() + 18.0, y), 12.0, name);
    let width = rect.width() - 62.0;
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
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Fold(id));
    }
}
