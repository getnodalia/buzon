// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The command palette: type what you want to do, or the folder you want to
//! reach, and press Return.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, CornerRadius, CursorIcon, FontSelection, Key, Modifiers, Rect, Role, ScrollArea,
    Sense, Stroke, TextEdit, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{icon, text, text_right};
use crate::Icon;

pub const SIZE: egui::Vec2 = vec2(560.0, 420.0);

pub struct Command {
    pub id: u64,
    pub name: String,
    pub icon: Icon,
    /// Where it is, or its shortcut.
    pub hint: String,
}

#[derive(Default)]
pub struct Model {
    pub query: String,
    /// What matches the query, best first; the host filters.
    pub found: Vec<Command>,
    /// The one Return would run.
    pub chosen: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Query,
    Run(u64),
    Close,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    ui.painter()
        .rect_filled(area, CornerRadius::same(18), look.paper);

    // The arrows choose and Return runs, without leaving the field.
    let count = model.found.len();
    ui.input_mut(|input| {
        if input.consume_key(Modifiers::NONE, Key::ArrowDown) && count > 0 {
            model.chosen = (model.chosen + 1) % count;
        }
        if input.consume_key(Modifiers::NONE, Key::ArrowUp) && count > 0 {
            model.chosen = (model.chosen + count - 1) % count;
        }
        if input.consume_key(Modifiers::NONE, Key::Escape) {
            actions.push(Action::Close);
        }
        if input.consume_key(Modifiers::NONE, Key::Enter) {
            if let Some(command) = model.found.get(model.chosen) {
                actions.push(Action::Run(command.id));
            }
        }
    });

    let top = Rect::from_min_max(area.min, pos2(area.right(), area.top() + 56.0));
    icon(
        ui.painter(),
        pos2(top.left() + 26.0, top.center().y),
        18.0,
        "search",
        look.quiet,
    );
    let inner = Rect::from_min_max(
        pos2(top.left() + 46.0, top.top() + 19.0),
        pos2(top.right() - 16.0, top.bottom() - 8.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        let response = ui.add(
            TextEdit::singleline(&mut model.query)
                .frame(egui::Frame::NONE)
                .hint_text(i18n(
                    "Type an action, a folder or a tag, or > for actions only",
                ))
                .font(FontSelection::FontId(look.regular(15.0)))
                .desired_width(f32::INFINITY),
        );
        response.request_focus();
        if response.changed() {
            model.chosen = 0;
            actions.push(Action::Query);
        }
    });
    ui.painter()
        .hline(area.x_range(), top.bottom(), Stroke::new(1.0, look.line));

    let list = Rect::from_min_max(
        pos2(area.left() + 8.0, top.bottom() + 8.0),
        pos2(area.right() - 8.0, area.bottom() - 8.0),
    );
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        ui.set_clip_rect(list);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (i, command) in model.found.iter().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                let chosen = i == model.chosen;
                response.widget_info(|| {
                    WidgetInfo::selected(Role::Button, true, chosen, &command.name)
                });
                if chosen {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(12), look.accent_soft);
                } else if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(12), look.hover);
                }
                let y = rect.center().y;
                icon(
                    ui.painter(),
                    pos2(rect.left() + 20.0, y),
                    17.0,
                    command.icon,
                    look.ink,
                );
                text(
                    ui,
                    pos2(rect.left() + 42.0, y),
                    &command.name,
                    look.medium(13.5),
                    look.ink,
                    rect.width() - 190.0,
                );
                text_right(
                    ui,
                    pos2(rect.right() - 12.0, y),
                    &command.hint,
                    look.regular(12.0),
                    look.quiet,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::Run(command.id));
                }
            }
        });
    });
}
