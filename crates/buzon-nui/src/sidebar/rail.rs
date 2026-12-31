// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The sidebar folded to a column of icons. Names are the host's to show, as
//! tooltips, and so are long presses.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, Role, ScrollArea, Sense, Spinner,
    Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use super::{mark_drop, menu_of, note, Action, Entry, Model, Row, COMPOSE, REFRESH};
use crate::list::Face;
use crate::look::Look;
use crate::widgets::{avatar, avatar_in, icon};

/// The side of an icon's button.
const CELL: f32 = 36.0;

pub(super) fn show(ui: &mut Ui, look: &Look, model: &Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    let x = area.center().x;

    let at = pos2(x, area.top() + 24.0);
    let refresh = button(ui, REFRESH, at, &i18n("Refresh"), false, look);
    if model.busy {
        let spot = Rect::from_center_size(at, vec2(16.0, 16.0));
        Spinner::new().color(look.quiet).paint_at(ui, spot);
    } else {
        let ink = if model.offline {
            look.accent
        } else {
            look.quiet
        };
        icon(ui.painter(), at, 16.0, "refresh", ink);
    }
    note(ui, REFRESH, refresh.rect);
    if refresh.clicked() {
        actions.push(Action::Refresh);
    }

    let at = pos2(x, area.top() + 68.0);
    let spot = Rect::from_center_size(at, vec2(CELL + 4.0, CELL + 4.0));
    let write = ui.interact(spot, ui.scope_id().with("compose"), Sense::click());
    write.widget_info(|| WidgetInfo::labeled(Role::Button, true, i18n("New Message")));
    note(ui, COMPOSE, spot);
    ui.painter()
        .circle_filled(at, spot.width() / 2.0, look.accent);
    icon(ui.painter(), at, 17.0, "mail", look.on_accent);
    if write.secondary_clicked() {
        actions.push(Action::ComposeFromTemplate);
    } else if write.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Compose);
    }

    let foot = model.places.len() as f32 * (CELL + 2.0) + 12.0;
    let list = Rect::from_min_max(
        pos2(area.left(), area.top() + 96.0),
        pos2(area.right(), area.bottom() - foot),
    );
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        ui.set_clip_rect(list);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for entry in &model.entries {
                    entry_cell(ui, look, model.dots, entry, actions);
                }
                if let Some(mark) = model.mark {
                    mark_drop(ui, look, mark);
                }
            });
    });

    let top = area.bottom() - foot + 4.0;
    rule(ui, look, x, top);
    ui.scope_builder(
        UiBuilder::new().max_rect(Rect::from_min_max(
            pos2(area.left(), top + 6.0),
            pos2(area.right(), area.bottom()),
        )),
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for row in &model.places {
                row_cell(ui, look, model.dots, row, actions);
            }
        },
    );
}

/// The ground of an icon's button: filled when chosen or under the pointer.
fn button(
    ui: &mut Ui,
    id: u64,
    at: egui::Pos2,
    name: &str,
    chosen: bool,
    look: &Look,
) -> egui::Response {
    let rect = Rect::from_center_size(at, vec2(CELL, CELL));
    let response = ui.interact(rect, ui.scope_id().with(("rail", id)), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, name.to_owned()));
    let radius = CornerRadius::same(12);
    let painter = ui.painter();
    if chosen {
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
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// How many are unread, or only that some are, at the corner of a button.
fn badge(ui: &Ui, look: &Look, at: egui::Pos2, count: usize, fresh: bool, dots: bool) {
    if count == 0 {
        return;
    }
    let fill = if fresh { look.accent } else { look.quiet };
    if dots {
        ui.painter().circle_filled(at, 4.0, fill);
        return;
    }
    let text = if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text, look.strong(10.0), Color32::WHITE);
    let size = vec2((galley.size().x + 8.0).max(15.0), 15.0);
    let pill = Rect::from_center_size(at, size);
    ui.painter().rect_filled(pill, CornerRadius::same(8), fill);
    ui.painter()
        .galley(pill.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

fn rule(ui: &Ui, look: &Look, x: f32, y: f32) {
    ui.painter().hline(
        x - 14.0..=x + 14.0,
        y,
        Stroke::new(1.0, look.line.lerp_to_gamma(look.ink, 0.08)),
    );
}

/// A line of the list `height` tall, and the middle of its button.
fn cell(ui: &mut Ui, id: u64, height: f32) -> egui::Pos2 {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    note(
        ui,
        id,
        Rect::from_center_size(rect.center(), vec2(CELL, height)),
    );
    rect.center()
}

fn row_cell(ui: &mut Ui, look: &Look, dots: bool, row: &Row, actions: &mut Vec<Action>) {
    let at = cell(ui, row.id, CELL);
    let response = button(ui, row.id, at, &row.name, row.chosen, look);
    match row.colour {
        Some(colour) => {
            ui.painter().circle_filled(at, 5.0, colour);
        }
        None => {
            let ink = if row.chosen { look.accent } else { look.quiet };
            icon(ui.painter(), at, 17.0, row.icon, ink);
        }
    }
    badge(ui, look, at + vec2(12.0, -11.0), row.count, row.fresh, dots);
    menu_of(&response, row.id, actions);
    if row.folds.is_some() && response.double_clicked() {
        actions.push(Action::Fold(row.id));
    } else if response.clicked() {
        actions.push(Action::Choose(row.id));
    }
}

fn entry_cell(ui: &mut Ui, look: &Look, dots: bool, entry: &Entry, actions: &mut Vec<Action>) {
    match entry {
        Entry::Row(row) => row_cell(ui, look, dots, row, actions),
        Entry::Gap => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
            rule(ui, look, rect.center().x, rect.center().y);
        }
        Entry::Group {
            id,
            name,
            open,
            icon: glyph,
        } => {
            let at = cell(ui, *id, CELL);
            let response = button(ui, *id, at, name, false, look);
            icon(ui.painter(), at - vec2(4.0, 0.0), 15.0, glyph, look.faint);
            let chevron = if *open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            icon(ui.painter(), at + vec2(10.0, 0.0), 9.0, chevron, look.faint);
            menu_of(&response, *id, actions);
            if response.clicked() {
                actions.push(Action::Fold(*id));
            }
        }
        Entry::Account {
            id,
            name,
            colour,
            face,
            unread,
            chosen,
            ..
        } => {
            let at = cell(ui, *id, CELL + 4.0);
            let response = button(ui, *id, at, name, *chosen, look);
            match (face, colour) {
                (Face::Picture(picture), _) => {
                    egui::Image::from_texture(picture)
                        .corner_radius(CornerRadius::same(14))
                        .paint_at(ui, Rect::from_center_size(at, vec2(28.0, 28.0)));
                }
                (Face::Emoji(emoji, fill), _) => {
                    avatar_in(ui, look, at, 14.0, "", *fill);
                    ui.painter().text(
                        at,
                        Align2::CENTER_CENTER,
                        emoji,
                        look.regular(15.0),
                        Color32::WHITE,
                    );
                }
                (_, Some(colour)) => avatar_in(ui, look, at, 14.0, name, *colour),
                _ => avatar(ui, look, at, 14.0, name),
            }
            badge(ui, look, at + vec2(13.0, -12.0), *unread, true, dots);
            menu_of(&response, *id, actions);
            if response.clicked() {
                actions.push(Action::Choose(*id));
            }
        }
    }
}
