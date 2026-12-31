// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The whole window: the sidebar on the window itself, and one sheet beside it
//! with the list and what is being read or written.

use buzon_i18n::i18n;
use egui::{pos2, vec2, CornerRadius, Rect, Stroke, Ui, UiBuilder};
use nodalia_theme::window_controls;

use crate::look::Look;
use crate::{composer, contacts, gallery, list, reader, sidebar};

const GAP: f32 = 8.0;

pub enum Right {
    Reader(reader::Model),
    Composer(composer::Model),
}

/// What the sheet shows.
pub enum Page {
    Mail { list: list::Model, right: Right },
    Contacts(contacts::Model),
    Attachments(gallery::Model),
}

pub struct Model {
    /// `None` hides the sidebar.
    pub sidebar: Option<sidebar::Model>,
    pub page: Page,
    /// Draw the window buttons; off where the desktop draws them.
    pub controls: bool,
    pub focused: bool,
    pub maximized: bool,
}

#[derive(Default)]
pub struct Outcome {
    pub sidebar: Vec<sidebar::Action>,
    pub list: Vec<list::Action>,
    pub reader: Vec<reader::Action>,
    pub composer: Vec<composer::Action>,
    pub contacts: contacts::Outcome,
    pub gallery: Vec<gallery::Action>,
    pub window: Option<window_controls::Action>,
    /// Where the bodies of the open messages go.
    pub bodies: Vec<reader::Slot>,
    /// Where the editor of the composer goes.
    pub editor: Option<Rect>,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model) -> Outcome {
    let mut outcome = Outcome::default();
    let window = ui.max_rect();
    ui.painter()
        .rect_filled(window, CornerRadius::ZERO, look.window);

    let mut left = window.left() + GAP;
    if let Some(side) = &model.sidebar {
        let rect = Rect::from_min_max(
            window.min,
            pos2(window.left() + sidebar::WIDTH, window.bottom()),
        );
        ui.scope_builder(UiBuilder::new().id_salt("sidebar").max_rect(rect), |ui| {
            sidebar::show(ui, look, side, &mut outcome.sidebar);
        });
        left = rect.right();
    }

    let sheet = Rect::from_min_max(pos2(left, window.top() + GAP), window.max - vec2(GAP, GAP));
    ui.painter()
        .rect_filled(sheet, CornerRadius::same(16), look.paper);
    let controls = if model.controls {
        window_controls::WIDTH + 14.0
    } else {
        0.0
    };
    match &mut model.page {
        Page::Mail { list, right } => {
            let split = sheet.left() + list::WIDTH;
            let rect = Rect::from_min_max(sheet.min, pos2(split, sheet.bottom()));
            ui.scope_builder(UiBuilder::new().id_salt("list").max_rect(rect), |ui| {
                list::show(ui, look, list, &mut outcome.list);
            });
            ui.painter()
                .vline(split, sheet.y_range(), Stroke::new(1.0, look.line));
            let rect = Rect::from_min_max(pos2(split + 1.0, sheet.top()), sheet.max);
            ui.scope_builder(
                UiBuilder::new().id_salt("right").max_rect(rect),
                |ui| match right {
                    Right::Reader(model) => {
                        outcome.bodies =
                            reader::show(ui, look, model, controls, &mut outcome.reader);
                    }
                    Right::Composer(model) => {
                        outcome.editor = Some(composer::show(
                            ui,
                            look,
                            model,
                            controls,
                            &mut outcome.composer,
                        ));
                    }
                },
            );
        }
        Page::Contacts(contacts) => {
            ui.scope_builder(UiBuilder::new().id_salt("contacts").max_rect(sheet), |ui| {
                outcome.contacts = contacts::show(ui, look, contacts, controls);
            });
        }
        Page::Attachments(gallery) => {
            ui.scope_builder(UiBuilder::new().id_salt("gallery").max_rect(sheet), |ui| {
                gallery::show(ui, look, gallery, controls, &mut outcome.gallery);
            });
        }
    }

    if model.controls {
        let bar = Rect::from_min_size(
            pos2(sheet.right() - controls, sheet.top() + 17.0),
            vec2(window_controls::WIDTH, 28.0),
        );
        outcome.window = window_controls::show(
            ui,
            bar,
            &look.palette,
            look.mode,
            model.focused,
            model.maximized,
            window_controls::Labels {
                minimize: &i18n("Minimize"),
                maximize: &i18n("Maximize"),
                restore: &i18n("Restore"),
                close: &i18n("Close"),
            },
        );
    }
    outcome
}
