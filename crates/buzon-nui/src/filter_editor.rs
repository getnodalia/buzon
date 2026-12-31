// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! A filter, read as a sentence: where these things hold, do these things.
//! Smart folders are the same conditions without the second half.

use buzon_i18n::{i18n, i18n_f};
use egui::{
    pos2, vec2, CornerRadius, CursorIcon, FontSelection, Rect, Role, ScrollArea, Sense, TextEdit,
    Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{icon, icon_button_as, pill, text};

pub const SIZE: egui::Vec2 = vec2(720.0, 560.0);

pub struct Condition {
    /// "Subject", "From address"...
    pub field: String,
    /// "contains", "starts with"...
    pub test: String,
    pub value: String,
    /// Some tests need no words, such as "Sender is in Contacts".
    pub takes_value: bool,
}

pub struct Step {
    /// "Move to", "Mark as Read"...
    pub action: String,
    /// The folder or addresses, or `None` when the action takes nothing.
    pub target: Option<String>,
    /// It deletes for good.
    pub danger: bool,
}

pub struct Model {
    pub title: String,
    pub name: String,
    /// The account it applies to, or `None` for smart folders over all.
    pub account: Option<String>,
    /// Every condition must hold, rather than any one.
    pub all: bool,
    pub conditions: Vec<Condition>,
    /// Empty for a smart folder.
    pub steps: Vec<Step>,
    pub has_steps: bool,
    /// Why it cannot be saved yet, or empty.
    pub problem: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Account,
    Match(bool),
    Field(usize),
    Test(usize),
    Value(usize),
    RemoveCondition(usize),
    AddCondition,
    Step(usize),
    Target(usize),
    RemoveStep(usize),
    AddStep,
    Save,
    Cancel,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    ui.painter()
        .rect_filled(area, CornerRadius::same(20), look.paper);
    let inner = area.shrink(24.0);
    text(
        ui,
        pos2(inner.left(), inner.top() + 10.0),
        &model.title,
        look.strong(18.0),
        look.ink,
        inner.width() - 40.0,
    );
    let close = pos2(inner.right() - 10.0, inner.top() + 10.0);
    let id = ui.scope_id().with("close");
    if icon_button_as(ui, look, id, close, "close", &i18n("Close"), false).clicked() {
        actions.push(Action::Cancel);
    }

    let body = Rect::from_min_max(
        pos2(inner.left(), inner.top() + 36.0),
        pos2(inner.right(), inner.bottom() - 48.0),
    );
    ui.scope_builder(UiBuilder::new().id_salt("rules").max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let name = Rect::from_min_size(row.min, vec2(row.width() * 0.6, 34.0));
            field(
                ui,
                look,
                name,
                "name",
                &mut model.name,
                &i18n("Name (optional)"),
            );
            if let Some(account) = &model.account {
                let at = Rect::from_min_max(pos2(name.right() + 8.0, row.top()), row.max);
                if choice(ui, look, at, "account", account) {
                    actions.push(Action::Account);
                }
            }

            // Where all, or any one, of these holds.
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
            let y = row.center().y;
            let w = text(
                ui,
                pos2(row.left(), y),
                &i18n("Where"),
                look.strong(14.0),
                look.ink,
                120.0,
            );
            let mut x = row.left() + w + 14.0;
            for (all, label) in [
                (true, i18n("All must match")),
                (false, i18n("Any one may match")),
            ] {
                let width = crate::widgets::line(ui, &label, look.medium(12.5), look.ink, 200.0)
                    .size()
                    .x
                    + 28.0;
                let at = Rect::from_min_size(pos2(x, y - 15.0), vec2(width, 30.0));
                let chosen = model.all == all;
                let response = ui.interact(at, ui.scope_id().with(("match", all)), Sense::click());
                response
                    .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, chosen, &label));
                let (fill, ink) = if chosen {
                    (look.ink, look.paper)
                } else {
                    (look.sunken, look.ink)
                };
                ui.painter().rect_filled(at, CornerRadius::same(15), fill);
                text(
                    ui,
                    pos2(at.left() + 14.0, y),
                    &label,
                    look.medium(12.5),
                    ink,
                    width,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::Match(all));
                }
                x += width + 6.0;
            }

            let count = model.conditions.len();
            for (i, condition) in model.conditions.iter_mut().enumerate() {
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                let w = row.width() - 42.0;
                let first = Rect::from_min_size(row.min, vec2(w * 0.30, 34.0));
                let second =
                    Rect::from_min_size(pos2(first.right() + 8.0, row.top()), vec2(w * 0.24, 34.0));
                if choice(ui, look, first, ("field", i), &condition.field) {
                    actions.push(Action::Field(i));
                }
                if choice(ui, look, second, ("test", i), &condition.test) {
                    actions.push(Action::Test(i));
                }
                if condition.takes_value {
                    let at = Rect::from_min_max(
                        pos2(second.right() + 8.0, row.top()),
                        pos2(row.right() - 42.0, row.bottom()),
                    );
                    let hint = i18n("Text to match");
                    if field(ui, look, at, ("value", i), &mut condition.value, &hint) {
                        actions.push(Action::Value(i));
                    }
                }
                let n = (i + 1).to_string();
                let label = i18n_f("Condition {n}", &[("n", &n)]);
                let remove = ui.scope_id().with(("remove-condition", i));
                let at = pos2(row.right() - 17.0, row.center().y);
                if count > 1
                    && icon_button_as(
                        ui,
                        look,
                        remove,
                        at,
                        "close",
                        &format!("{} ({label})", i18n("Remove condition")),
                        false,
                    )
                    .clicked()
                {
                    actions.push(Action::RemoveCondition(i));
                }
            }
            if add(ui, look, &i18n("Add Condition")) {
                actions.push(Action::AddCondition);
            }

            if !model.has_steps {
                return;
            }
            ui.add_space(8.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            text(
                ui,
                pos2(row.left(), row.center().y),
                &i18n("Then"),
                look.strong(14.0),
                look.ink,
                120.0,
            );
            for (i, step) in model.steps.iter_mut().enumerate() {
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                let w = row.width() - 42.0;
                let first = Rect::from_min_size(row.min, vec2(w * 0.38, 34.0));
                if choice(ui, look, first, ("step", i), &step.action) {
                    actions.push(Action::Step(i));
                }
                let rest = Rect::from_min_max(
                    pos2(first.right() + 8.0, row.top()),
                    pos2(row.right() - 42.0, row.bottom()),
                );
                if step.danger {
                    text(
                        ui,
                        pos2(rest.left() + 4.0, row.center().y),
                        &i18n("Permanently deletes the message"),
                        look.medium(12.5),
                        look.accent,
                        rest.width(),
                    );
                } else if let Some(target) = &step.target {
                    if choice(ui, look, rest, ("target", i), target) {
                        actions.push(Action::Target(i));
                    }
                }
                let remove = ui.scope_id().with(("remove-step", i));
                let at = pos2(row.right() - 17.0, row.center().y);
                if icon_button_as(ui, look, remove, at, "close", &i18n("Remove action"), false)
                    .clicked()
                {
                    actions.push(Action::RemoveStep(i));
                }
            }
            if add(ui, look, &i18n("Add Action")) {
                actions.push(Action::AddStep);
            }
        });
    });

    let y = inner.bottom() - 36.0;
    if !model.problem.is_empty() {
        text(
            ui,
            pos2(inner.left(), y + 18.0),
            &model.problem,
            look.medium(12.5),
            look.accent,
            inner.width() - 240.0,
        );
    }
    let save = Rect::from_min_size(pos2(inner.right() - 112.0, y), vec2(112.0, 36.0));
    if pill(ui, look, save, None, &i18n("Save"), true).clicked() && model.problem.is_empty() {
        actions.push(Action::Save);
    }
    let cancel = Rect::from_min_size(pos2(save.left() - 112.0, y), vec2(104.0, 36.0));
    if pill(ui, look, cancel, None, &i18n("Cancel"), false).clicked() {
        actions.push(Action::Cancel);
    }
}

/// A value picked from a list; true when pressed.
fn choice(
    ui: &mut Ui,
    look: &Look,
    at: Rect,
    id: impl std::hash::Hash + std::fmt::Debug + Copy,
    value: &str,
) -> bool {
    let id = ui.scope_id().with(id);
    let response = ui.interact(at, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, value));
    let fill = if response.hovered() || response.has_focus() {
        look.sunken.lerp_to_gamma(look.ink, 0.07)
    } else {
        look.sunken
    };
    ui.painter().rect_filled(at, CornerRadius::same(17), fill);
    text(
        ui,
        pos2(at.left() + 14.0, at.center().y),
        value,
        look.medium(13.0),
        look.ink,
        at.width() - 40.0,
    );
    icon(
        ui.painter(),
        pos2(at.right() - 16.0, at.center().y),
        11.0,
        "chevron-down",
        look.quiet,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A line of text; true when it changed.
fn field(
    ui: &mut Ui,
    look: &Look,
    at: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    value: &mut String,
    hint: &str,
) -> bool {
    ui.painter()
        .rect_filled(at, CornerRadius::same(17), look.sunken);
    let inner = Rect::from_min_max(at.min + vec2(14.0, 8.0), at.max - vec2(12.0, 4.0));
    let mut changed = false;
    ui.scope_builder(UiBuilder::new().id_salt(id).max_rect(inner), |ui| {
        let response = ui.add(
            TextEdit::singleline(value)
                .frame(egui::Frame::NONE)
                .hint_text(hint)
                .font(FontSelection::FontId(look.regular(13.0)))
                .desired_width(f32::INFINITY),
        );
        response.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, hint));
        changed = response.changed();
    });
    changed
}

/// A quiet "add another" line; true when pressed.
fn add(ui: &mut Ui, look: &Look, label: &str) -> bool {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let width = crate::widgets::line(ui, label, look.medium(13.0), look.ink, 240.0)
        .size()
        .x
        + 40.0;
    let at = Rect::from_min_size(row.min, vec2(width, 30.0));
    let response = ui.interact(at, ui.scope_id().with(("add", label)), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(at, CornerRadius::same(15), look.hover);
    }
    icon(
        ui.painter(),
        pos2(at.left() + 14.0, at.center().y),
        13.0,
        "plus",
        look.accent,
    );
    text(
        ui,
        pos2(at.left() + 28.0, at.center().y),
        label,
        look.medium(13.0),
        look.accent,
        width,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
