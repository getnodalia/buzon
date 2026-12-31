// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! A passing notice at the bottom of the window, such as "Message sent" with
//! its Undo, and the time left to use it.

use egui::{pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Role, Sense, Ui, WidgetInfo};

use crate::look::Look;
use crate::widgets::line;

pub struct Model {
    pub message: String,
    /// The button, such as "Undo", or empty for none.
    pub action: String,
    /// How much of its time is left, from 1 down to 0.
    pub left: f32,
}

/// Draws the notice centred above `bottom` and says whether its button was pressed.
pub fn show(ui: &mut Ui, look: &Look, area: Rect, model: &Model) -> bool {
    let message = line(ui, &model.message, look.medium(13.0), look.paper, 420.0);
    let action = (!model.action.is_empty())
        .then(|| line(ui, &model.action, look.strong(13.0), look.paper, 160.0));
    let extra = action.as_ref().map_or(0.0, |a| a.size().x + 28.0);
    let width = message.size().x + extra + 40.0;
    let rect = Rect::from_min_size(
        pos2(area.center().x - width / 2.0, area.bottom() - 64.0),
        vec2(width, 44.0),
    );
    ui.painter()
        .rect_filled(rect, CornerRadius::same(22), look.ink);
    let y = rect.center().y;
    ui.painter().galley(
        pos2(rect.left() + 20.0, y - message.size().y / 2.0),
        message,
        look.paper,
    );
    let mut pressed = false;
    if let Some(action) = action {
        let button = Rect::from_min_size(
            pos2(rect.right() - action.size().x - 30.0, y - 15.0),
            vec2(action.size().x + 20.0, 30.0),
        );
        let response = ui.interact(button, ui.scope_id().with("toast"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &model.action));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(
                button,
                CornerRadius::same(15),
                Color32::from_white_alpha(30),
            );
        }
        ui.painter().galley(
            pos2(button.left() + 10.0, y - action.size().y / 2.0),
            action,
            look.paper,
        );
        pressed = response.on_hover_cursor(CursorIcon::PointingHand).clicked();
    }
    if model.left > 0.0 {
        let bar = Rect::from_min_size(
            pos2(rect.left() + 22.0, rect.bottom() - 4.0),
            vec2((rect.width() - 44.0) * model.left.min(1.0), 2.0),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(1), look.accent);
    }
    pressed
}
