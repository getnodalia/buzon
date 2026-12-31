// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Settings and editors: titled groups of rows, each a name, an explanation and
//! one control. Preferences, accounts, filters and contacts are all made of it.

use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, FontSelection, Margin, Rect, Response, Role,
    Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{icon, line, text};

/// What a row lets the person set.
pub enum Control {
    Switch(bool),
    /// The current value of a list to pick from.
    Choice(String),
    /// A line of text, edited in place.
    Text {
        value: String,
        hint: String,
    },
    /// A secret: the host puts its password entry here, so it never lives in the
    /// interface's memory.
    Secret,
    Slider {
        value: f32,
        min: f32,
        max: f32,
        shown: String,
    },
    Button(String),
    /// Several buttons side by side, such as a key's "Trust" and "Delete".
    Buttons(Vec<String>),
    /// Room for something the host draws, such as the HTML editor of a signature.
    Host(f32),
    /// Colours to pick one from, and which is chosen.
    Colours(Vec<Color32>, usize),
    /// A fact, or a row that only leads somewhere else.
    Value(String),
    Open,
}

pub struct Row {
    pub id: u64,
    pub title: String,
    pub subtitle: String,
    pub control: Control,
    pub enabled: bool,
    /// The colour of a tag, shown before its name.
    pub dot: Option<Color32>,
}

impl Row {
    pub fn new(id: u64, title: impl Into<String>, control: Control) -> Self {
        Self {
            id,
            title: title.into(),
            subtitle: String::new(),
            control,
            enabled: true,
            dot: None,
        }
    }

    pub fn dot(mut self, colour: Color32) -> Self {
        self.dot = Some(colour);
        self
    }

    pub fn about(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }
}

pub struct Section {
    pub title: String,
    pub hint: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Toggle(u64, bool),
    Choose(u64, Rect),
    Changed(u64),
    Slide(u64, f32),
    Press(u64),
    /// One of a row of several buttons.
    PressAt(u64, usize),
}

/// Where the host puts something of its own: a password entry, an editor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Secret {
    pub row: u64,
    pub rect: Rect,
}

#[derive(Default)]
pub struct Outcome {
    pub actions: Vec<Action>,
    pub secrets: Vec<Secret>,
    /// The rooms of [`Control::Host`] rows.
    pub hosted: Vec<Secret>,
}

pub fn show(ui: &mut Ui, look: &Look, sections: &mut [Section], outcome: &mut Outcome) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for section in sections {
        if !section.title.is_empty() {
            ui.add_space(8.0);
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            text(
                ui,
                pos2(rect.left() + 4.0, rect.center().y),
                &section.title,
                look.strong(14.0),
                look.ink,
                rect.width(),
            );
        }
        if !section.hint.is_empty() {
            let galley = ui.painter().layout(
                section.hint.clone(),
                look.regular(12.0),
                look.quiet,
                ui.available_width() - 8.0,
            );
            let (rect, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), galley.size().y + 8.0),
                Sense::hover(),
            );
            ui.painter()
                .galley(rect.min + vec2(4.0, 0.0), galley, look.quiet);
        }
        // The rows of a group share one outline, with a hairline between them.
        let top = ui.cursor().top();
        let outline = ui.painter().add(egui::Shape::Noop);
        let count = section.rows.len();
        let mut across = ui.max_rect().x_range();
        for (i, row) in section.rows.iter_mut().enumerate() {
            let rect = draw(ui, look, row, outcome);
            across = rect.x_range();
            if i + 1 < count {
                ui.painter().hline(
                    rect.left() + 16.0..=rect.right() - 16.0,
                    rect.bottom(),
                    Stroke::new(1.0, look.line),
                );
            }
        }
        let bottom = ui.cursor().top();
        let rect = Rect::from_x_y_ranges(across, top..=bottom);
        ui.painter().set(
            outline,
            egui::Shape::rect_stroke(
                rect,
                CornerRadius::same(14),
                Stroke::new(1.0, look.line.lerp_to_gamma(look.ink, 0.06)),
                StrokeKind::Inside,
            ),
        );
        ui.add_space(12.0);
    }
}

fn draw(ui: &mut Ui, look: &Look, row: &mut Row, outcome: &mut Outcome) -> Rect {
    let width = ui.available_width();
    if let Control::Host(height) = row.control {
        let (rect, _) = ui.allocate_exact_size(vec2(width, height + 34.0), Sense::hover());
        text(
            ui,
            pos2(rect.left() + 16.0, rect.top() + 18.0),
            &row.title,
            look.medium(13.5),
            look.ink,
            width - 32.0,
        );
        let room = Rect::from_min_max(
            pos2(rect.left() + 16.0, rect.top() + 32.0),
            pos2(rect.right() - 16.0, rect.bottom() - 10.0),
        );
        ui.painter()
            .rect_filled(room, CornerRadius::same(12), look.sunken);
        outcome.hosted.push(Secret {
            row: row.id,
            rect: room,
        });
        return rect;
    }
    let control = control_width(ui, look, &row.control, width);
    let room = (width - control - 48.0).max(80.0);
    let subtitle = (!row.subtitle.is_empty()).then(|| {
        ui.painter()
            .layout(row.subtitle.clone(), look.regular(12.0), look.quiet, room)
    });
    let height = subtitle
        .as_ref()
        .map_or(48.0, |g| (g.size().y + 38.0).max(56.0));
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let ink = if row.enabled { look.ink } else { look.faint };
    let mut x = rect.left() + 16.0;
    if let Some(colour) = row.dot {
        ui.painter()
            .circle_filled(pos2(x + 5.0, rect.center().y), 5.0, colour);
        x += 20.0;
    }
    match subtitle {
        Some(galley) => {
            let top = rect.center().y - (galley.size().y + 20.0) / 2.0;
            text(
                ui,
                pos2(x, top + 9.0),
                &row.title,
                look.medium(13.5),
                ink,
                room,
            );
            ui.painter().galley(pos2(x, top + 20.0), galley, look.quiet);
        }
        None => {
            text(
                ui,
                pos2(x, rect.center().y),
                &row.title,
                look.medium(13.5),
                ink,
                room,
            );
        }
    }

    let at = Rect::from_min_max(
        pos2(rect.right() - 16.0 - control, rect.center().y - 16.0),
        pos2(rect.right() - 16.0, rect.center().y + 16.0),
    );
    let id = ui.scope_id().with(("row", row.id));
    let title = row.title.clone();
    match &mut row.control {
        Control::Switch(on) => {
            let response = switch(ui, look, at, id, &title, *on, row.enabled);
            if response.clicked() {
                *on = !*on;
                outcome.actions.push(Action::Toggle(row.id, *on));
            }
        }
        Control::Choice(value) => {
            let response = button(ui, look, at, id, value, Some("chevron-down"), row.enabled);
            if response.clicked() {
                outcome.actions.push(Action::Choose(row.id, at));
            }
        }
        Control::Button(label) => {
            if button(ui, look, at, id, label, None, row.enabled).clicked() {
                outcome.actions.push(Action::Press(row.id));
            }
        }
        Control::Buttons(labels) => {
            let mut right = at.right();
            for (i, label) in labels.iter().enumerate().rev() {
                let width = line(ui, label, look.medium(12.5), look.ink, 200.0).size().x + 28.0;
                let one =
                    Rect::from_min_max(pos2(right - width, at.top()), pos2(right, at.bottom()));
                if button(ui, look, one, id.with(i), label, None, row.enabled).clicked() {
                    outcome.actions.push(Action::PressAt(row.id, i));
                }
                right -= width + 6.0;
            }
        }
        Control::Colours(colours, chosen) => {
            let mut x = at.right() - 12.0;
            for (i, colour) in colours.iter().enumerate().rev() {
                let centre = pos2(x, at.center().y);
                let dot = Rect::from_center_size(centre, vec2(24.0, 24.0));
                let response = ui.interact(dot, id.with(i), Sense::click());
                let on = i == *chosen;
                let name = format!("{title} {}", i + 1);
                response.widget_info(|| {
                    WidgetInfo::selected(Role::RadioButton, row.enabled, on, &name)
                });
                ui.painter().circle_filled(centre, 9.0, *colour);
                if on || response.has_focus() {
                    ui.painter()
                        .circle_stroke(centre, 12.0, Stroke::new(1.5, look.ink));
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    *chosen = i;
                    outcome.actions.push(Action::PressAt(row.id, i));
                }
                x -= 28.0;
            }
        }
        // Drawn whole above.
        Control::Host(_) => {}
        Control::Value(value) => {
            let galley = line(ui, value, look.regular(13.0), look.quiet, at.width());
            ui.painter().galley(
                pos2(
                    at.right() - galley.size().x,
                    at.center().y - galley.size().y / 2.0,
                ),
                galley,
                look.quiet,
            );
        }
        Control::Open => {
            icon(
                ui.painter(),
                pos2(at.right() - 8.0, at.center().y),
                14.0,
                "chevron-right",
                look.faint,
            );
            let response = ui.interact(rect, id, Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &title));
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                outcome.actions.push(Action::Press(row.id));
            }
        }
        Control::Text { value, hint } => {
            ui.painter()
                .rect_filled(at, CornerRadius::same(16), look.sunken);
            let inner = at.shrink2(vec2(12.0, 4.0));
            ui.scope_builder(UiBuilder::new().id_salt(id).max_rect(inner), |ui| {
                let response = ui.add_enabled(
                    row.enabled,
                    TextEdit::singleline(value)
                        .frame(egui::Frame::NONE)
                        .hint_text(hint.as_str())
                        .font(FontSelection::FontId(look.regular(13.0)))
                        .margin(Margin {
                            left: 0,
                            right: 0,
                            top: 7,
                            bottom: 0,
                        })
                        .desired_width(f32::INFINITY),
                );
                response.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, &title));
                if response.changed() {
                    outcome.actions.push(Action::Changed(row.id));
                }
            });
        }
        Control::Secret => {
            ui.painter()
                .rect_filled(at, CornerRadius::same(16), look.sunken);
            outcome.secrets.push(Secret {
                row: row.id,
                rect: at,
            });
        }
        Control::Slider {
            value,
            min,
            max,
            shown,
        } => {
            let track = Rect::from_min_max(
                pos2(at.left(), at.center().y - 2.0),
                pos2(at.right() - 52.0, at.center().y + 2.0),
            );
            let response = ui.interact(track.expand2(vec2(8.0, 12.0)), id, Sense::click_and_drag());
            response.widget_info(|| WidgetInfo::slider(row.enabled, f64::from(*value), &title));
            if let Some(pointer) = response.interact_pointer_pos() {
                let t = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
                *value = *min + t * (*max - *min);
                outcome.actions.push(Action::Slide(row.id, *value));
            }
            let t = ((*value - *min) / (*max - *min)).clamp(0.0, 1.0);
            let knob = pos2(track.left() + t * track.width(), track.center().y);
            ui.painter().rect_filled(
                track,
                CornerRadius::same(2),
                look.sunken.lerp_to_gamma(look.ink, 0.12),
            );
            ui.painter().rect_filled(
                Rect::from_min_max(track.min, pos2(knob.x, track.bottom())),
                CornerRadius::same(2),
                look.accent,
            );
            ui.painter()
                .circle(knob, 8.0, look.paper, Stroke::new(2.0, look.accent));
            let galley = line(ui, shown, look.regular(12.0), look.quiet, 48.0);
            ui.painter().galley(
                pos2(
                    at.right() - galley.size().x,
                    at.center().y - galley.size().y / 2.0,
                ),
                galley,
                look.quiet,
            );
        }
    }
    rect
}

fn control_width(ui: &Ui, look: &Look, control: &Control, row: f32) -> f32 {
    let label = |text: &str, extra: f32| {
        line(ui, text, look.medium(12.5), look.ink, row * 0.45)
            .size()
            .x
            + extra
    };
    match control {
        Control::Switch(_) => 42.0,
        Control::Choice(value) => label(value, 44.0),
        Control::Button(value) => label(value, 32.0),
        Control::Value(value) => {
            line(ui, value, look.regular(13.0), look.ink, row * 0.55)
                .size()
                .x
                + 2.0
        }
        Control::Open => 16.0,
        Control::Buttons(labels) => labels.iter().map(|l| label(l, 34.0)).sum(),
        Control::Host(_) => 0.0,
        Control::Colours(colours, _) => colours.len() as f32 * 28.0,
        Control::Text { .. } | Control::Secret => (row * 0.44).min(320.0),
        Control::Slider { .. } => 220.0,
    }
}

pub(crate) fn switch(
    ui: &mut Ui,
    look: &Look,
    at: Rect,
    id: egui::Id,
    label: &str,
    on: bool,
    enabled: bool,
) -> Response {
    let rect = Rect::from_center_size(pos2(at.right() - 21.0, at.center().y), vec2(42.0, 24.0));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
    let t = ui
        .ctx()
        .animate_bool_with_time(id, on, if look.still { 0.0 } else { 0.12 });
    let off = look.sunken.lerp_to_gamma(look.ink, 0.22);
    let mut fill = off.lerp_to_gamma(look.accent, t);
    if !enabled {
        fill = fill.gamma_multiply(0.5);
    }
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    ui.painter().circle_filled(
        pos2(rect.left() + 12.0 + t * 18.0, rect.center().y),
        9.0,
        egui::Color32::WHITE,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(14),
            Stroke::new(2.0, look.accent),
            StrokeKind::Outside,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A small pill, with an icon after the words.
pub(crate) fn button(
    ui: &mut Ui,
    look: &Look,
    at: Rect,
    id: egui::Id,
    label: &str,
    after: Option<&'static str>,
    enabled: bool,
) -> Response {
    let rect = Rect::from_center_size(at.center(), vec2(at.width(), 30.0));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let fill = if response.hovered() {
        look.sunken.lerp_to_gamma(look.ink, 0.08)
    } else {
        look.sunken
    };
    ui.painter().rect_filled(rect, CornerRadius::same(15), fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(15),
            Stroke::new(2.0, look.accent),
            StrokeKind::Inside,
        );
    }
    let ink = if enabled { look.ink } else { look.faint };
    let room = rect.width() - if after.is_some() { 40.0 } else { 24.0 };
    text(
        ui,
        pos2(rect.left() + 14.0, rect.center().y),
        label,
        look.medium(12.5),
        ink,
        room + 4.0,
    );
    if let Some(name) = after {
        icon(
            ui.painter(),
            pos2(rect.right() - 16.0, rect.center().y),
            11.0,
            name,
            look.quiet,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}
