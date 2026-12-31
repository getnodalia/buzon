// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! A question, with its answers at the bottom; some ask for a few things first.

use egui::{pos2, vec2, CornerRadius, Rect, Sense, Ui, UiBuilder};

use crate::form;
use crate::look::Look;
use crate::widgets::pill;

pub const WIDTH: f32 = 440.0;

pub struct Button {
    pub name: String,
    pub main: bool,
}

pub struct Model {
    pub title: String,
    pub body: String,
    pub sections: Vec<form::Section>,
    pub buttons: Vec<Button>,
}

#[derive(Default)]
pub struct Outcome {
    pub pressed: Option<usize>,
    pub form: form::Outcome,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model) -> Outcome {
    let mut outcome = Outcome::default();
    let area = ui.max_rect();
    ui.painter()
        .rect_filled(area, CornerRadius::same(20), look.paper);
    let inner = area.shrink(24.0);
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        let title = ui.painter().layout(
            model.title.clone(),
            look.strong(18.0),
            look.ink,
            ui.available_width(),
        );
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), title.size().y + 8.0),
            Sense::hover(),
        );
        ui.painter().galley(rect.min, title, look.ink);
        if !model.body.is_empty() {
            let body = ui.painter().layout(
                model.body.clone(),
                look.regular(13.5),
                look.quiet,
                ui.available_width(),
            );
            let (rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), body.size().y + 14.0),
                Sense::hover(),
            );
            ui.painter().galley(rect.min, body, look.quiet);
        }
        form::show(ui, look, &mut model.sections, &mut outcome.form);
    });

    let mut x = area.right() - 24.0;
    let y = area.bottom() - 24.0 - 36.0;
    for (i, button) in model.buttons.iter().enumerate().rev() {
        let width = ui
            .painter()
            .layout_no_wrap(button.name.clone(), look.medium(13.5), look.ink)
            .size()
            .x
            + 40.0;
        let rect = Rect::from_min_size(pos2(x - width, y), vec2(width, 36.0));
        if pill(ui, look, rect, None, &button.name, button.main).clicked() {
            outcome.pressed = Some(i);
        }
        x -= width + 8.0;
    }
    outcome
}
