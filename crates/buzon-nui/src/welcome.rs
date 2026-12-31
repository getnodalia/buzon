// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The first run, and adding an account: pick where your mail lives, then say
//! how to get in.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Rect, Role, ScrollArea, Sense, Stroke,
    StrokeKind, TextureHandle, Ui, UiBuilder, WidgetInfo,
};

use crate::form;
use crate::look::Look;
use crate::widgets::{icon, icon_button, pill, text};
use crate::Icon;

const COLUMN: f32 = 460.0;
const LIST: f32 = 560.0;
const BAR: f32 = 14.0;

pub struct Provider {
    pub id: u64,
    pub name: String,
    pub detail: String,
    pub icon: Icon,
    /// The service's own mark, shown instead of `icon` when there is one.
    pub mark: Option<TextureHandle>,
}

pub enum Step {
    Providers {
        providers: Vec<Provider>,
        /// Whether the view names itself, or the screen around it already does.
        heading: bool,
        /// Whether to offer bringing settings over from elsewhere.
        import: bool,
    },
    Details {
        title: String,
        sections: Vec<form::Section>,
        /// Why signing in failed, or empty.
        error: String,
        busy: bool,
    },
}

pub struct Model {
    pub step: Step,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Pick(u64),
    Import,
    Back,
    Connect,
}

#[derive(Default)]
pub struct Outcome {
    pub actions: Vec<Action>,
    pub form: form::Outcome,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model) -> Outcome {
    let mut outcome = Outcome::default();
    let area = ui.max_rect();
    // Under a screen that has its own title, that screen's ground shows.
    let bare = matches!(model.step, Step::Providers { heading: false, .. });
    if !bare {
        ui.painter()
            .rect_filled(area, CornerRadius::ZERO, look.paper);
    }
    let width = COLUMN.min(area.width() - 40.0);
    let column = Rect::from_min_max(
        pos2(area.center().x - width / 2.0, area.top() + 72.0),
        pos2(area.center().x + width / 2.0, area.bottom() - 16.0),
    );
    let centred = |ui: &Ui, y: f32, words: &str, font: egui::FontId, ink| {
        ui.painter().text(
            pos2(column.center().x, y),
            Align2::CENTER_CENTER,
            words,
            font,
            ink,
        );
    };
    match &mut model.step {
        Step::Providers {
            providers,
            heading,
            import,
        } => {
            let mut top = area.top() + 8.0;
            if *heading {
                centred(
                    ui,
                    column.top(),
                    &i18n("Add your account"),
                    look.strong(24.0),
                    look.ink,
                );
                centred(
                    ui,
                    column.top() + 34.0,
                    &i18n("Where is your mail?"),
                    look.regular(13.5),
                    look.quiet,
                );
                top = column.top() + 66.0;
            }
            // Wider than a form, so the explanations fit, with room beside the
            // cards for the scroll bar.
            let half = LIST.min(area.width() - 40.0) / 2.0;
            let list = Rect::from_min_max(
                pos2(area.center().x - half, top),
                pos2(area.center().x + half + BAR, column.bottom()),
            );
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let width = ui.available_width() - BAR;
                    for provider in providers {
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(width, 58.0), Sense::click());
                        response.widget_info(|| {
                            WidgetInfo::labeled(Role::Button, true, &provider.name)
                        });
                        let hot = response.hovered() || response.has_focus();
                        let stroke = if hot {
                            look.accent
                        } else {
                            look.line.lerp_to_gamma(look.ink, 0.08)
                        };
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(16),
                            Stroke::new(1.0, stroke),
                            StrokeKind::Inside,
                        );
                        let y = rect.center().y;
                        ui.painter()
                            .circle_filled(pos2(rect.left() + 30.0, y), 17.0, look.sunken);
                        let at = pos2(rect.left() + 30.0, y);
                        match &provider.mark {
                            Some(mark) => {
                                ui.painter().image(
                                    mark.id(),
                                    Rect::from_center_size(at, vec2(20.0, 20.0)),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            None => icon(ui.painter(), at, 17.0, provider.icon, look.ink),
                        }
                        let x = rect.left() + 58.0;
                        text(
                            ui,
                            pos2(x, y - 9.0),
                            &provider.name,
                            look.medium(14.0),
                            look.ink,
                            rect.width() - 100.0,
                        );
                        text(
                            ui,
                            pos2(x, y + 10.0),
                            &provider.detail,
                            look.regular(12.0),
                            look.quiet,
                            rect.width() - 100.0,
                        );
                        icon(
                            ui.painter(),
                            pos2(rect.right() - 20.0, y),
                            13.0,
                            "chevron-right",
                            look.faint,
                        );
                        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                            outcome.actions.push(Action::Pick(provider.id));
                        }
                    }
                    if *import {
                        ui.add_space(4.0);
                        let (rect, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                        let button = Rect::from_center_size(rect.center(), vec2(220.0, 34.0));
                        if pill(
                            ui,
                            look,
                            button,
                            Some("import"),
                            &i18n("Import settings"),
                            false,
                        )
                        .clicked()
                        {
                            outcome.actions.push(Action::Import);
                        }
                    }
                });
            });
        }
        Step::Details {
            title,
            sections,
            error,
            busy,
        } => {
            if icon_button(
                ui,
                look,
                pos2(area.left() + 32.0, area.top() + 32.0),
                "arrow-left",
                &i18n("Back"),
                false,
            )
            .clicked()
            {
                outcome.actions.push(Action::Back);
            }
            centred(ui, column.top(), title, look.strong(22.0), look.ink);
            let body = Rect::from_min_max(
                pos2(column.left(), column.top() + 34.0),
                pos2(column.right(), column.bottom() - 60.0),
            );
            ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    form::show(ui, look, sections, &mut outcome.form);
                    if !error.is_empty() {
                        let galley = ui.painter().layout(
                            error.clone(),
                            look.medium(12.5),
                            look.accent,
                            ui.available_width(),
                        );
                        let (rect, _) = ui.allocate_exact_size(
                            vec2(ui.available_width(), galley.size().y),
                            Sense::hover(),
                        );
                        ui.painter().galley(rect.min, galley, look.accent);
                    }
                });
            });
            let button = Rect::from_center_size(
                pos2(column.center().x, column.bottom() - 30.0),
                vec2(200.0, 40.0),
            );
            let label = if *busy {
                i18n("Signing in…")
            } else {
                i18n("Sign In")
            };
            if pill(ui, look, button, None, &label, true).clicked() && !*busy {
                outcome.actions.push(Action::Connect);
            }
        }
    }
    outcome
}
