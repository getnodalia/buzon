// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Contacts: the people at the left, one of them at the right.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, CornerRadius, CursorIcon, FontSelection, Id, Pos2, Rect, Role, ScrollArea, Sense,
    Stroke, TextEdit, Ui, UiBuilder, WidgetInfo,
};

use crate::form;
use crate::list;
use crate::look::Look;
use crate::widgets::{avatar, icon, icon_button, paragraph, pill, text};

const LIST: f32 = 320.0;

pub struct Person {
    pub id: u64,
    pub name: String,
    pub detail: String,
}

pub struct Card {
    pub name: String,
    pub detail: String,
    /// The fields, as settings-like rows: read as facts or edited in place.
    pub sections: Vec<form::Section>,
    pub editing: bool,
}

#[derive(Default)]
pub struct Model {
    pub book: String,
    pub count: String,
    pub search: String,
    pub people: Vec<Person>,
    pub chosen: Option<u64>,
    pub card: Option<Card>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Book,
    Search,
    Choose(u64),
    Menu(u64),
    New,
    Import,
    Write,
    Edit,
    Save,
    Cancel,
    Delete,
}

#[derive(Default)]
pub struct Outcome {
    pub actions: Vec<Action>,
    pub form: form::Outcome,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model, controls: f32) -> Outcome {
    let mut outcome = Outcome::default();
    let area = ui.max_rect();
    let split = area.left() + LIST;

    // The list's header: the address book, new, import.
    let y = area.top() + 31.0;
    let width = text(
        ui,
        pos2(area.left() + 20.0, y - 9.0),
        &model.book,
        look.strong(17.0),
        look.ink,
        180.0,
    );
    icon(
        ui.painter(),
        pos2(area.left() + 34.0 + width, y - 9.0),
        12.0,
        "chevron-down",
        look.quiet,
    );
    let book = Rect::from_min_size(pos2(area.left() + 20.0, y - 20.0), vec2(width + 24.0, 24.0));
    if ui
        .interact(book, ui.scope_id().with("book"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        outcome.actions.push(Action::Book);
    }
    text(
        ui,
        pos2(area.left() + 20.0, y + 11.0),
        &model.count,
        look.regular(12.0),
        look.quiet,
        180.0,
    );
    if icon_button(
        ui,
        look,
        pos2(split - 27.0, y),
        "plus",
        &i18n("New Contact"),
        false,
    )
    .clicked()
    {
        outcome.actions.push(Action::New);
    }
    if icon_button(
        ui,
        look,
        pos2(split - 63.0, y),
        "import",
        &i18n("Import"),
        false,
    )
    .clicked()
    {
        outcome.actions.push(Action::Import);
    }

    let field = Rect::from_min_max(
        pos2(area.left() + 12.0, area.top() + 66.0),
        pos2(split - 12.0, area.top() + 100.0),
    );
    ui.painter()
        .rect_filled(field, CornerRadius::same(17), look.sunken);
    icon(
        ui.painter(),
        pos2(field.left() + 17.0, field.center().y),
        14.0,
        "search",
        look.quiet,
    );
    let inner = Rect::from_min_max(
        pos2(field.left() + 32.0, field.top() + 9.0),
        pos2(field.right() - 10.0, field.bottom() - 4.0),
    );
    ui.scope_builder(UiBuilder::new().id_salt("find").max_rect(inner), |ui| {
        let response = ui.add(
            TextEdit::singleline(&mut model.search)
                .frame(egui::Frame::NONE)
                .hint_text(i18n("Search…"))
                .font(FontSelection::FontId(look.regular(13.0)))
                .desired_width(f32::INFINITY),
        );
        if response.changed() {
            outcome.actions.push(Action::Search);
        }
    });

    let list = Rect::from_min_max(
        pos2(area.left(), field.bottom() + 8.0),
        pos2(split, area.bottom()),
    );
    ui.scope_builder(UiBuilder::new().id_salt("people").max_rect(list), |ui| {
        ui.set_clip_rect(list);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for person in &model.people {
                let (outer, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
                let chosen = model.chosen == Some(person.id);
                response
                    .widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, &person.name));
                let rect = outer.shrink2(vec2(8.0, 0.0));
                if chosen {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(12), look.accent_soft);
                } else if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(12), look.hover);
                }
                let y = rect.center().y;
                avatar(ui, look, pos2(rect.left() + 26.0, y), 16.0, &person.name);
                let x = rect.left() + 52.0;
                let room = rect.right() - x - 8.0;
                text(
                    ui,
                    pos2(x, y - 8.0),
                    &person.name,
                    look.medium(13.5),
                    look.ink,
                    room,
                );
                text(
                    ui,
                    pos2(x, y + 10.0),
                    &person.detail,
                    look.regular(12.0),
                    look.quiet,
                    room,
                );
                if response.secondary_clicked() {
                    outcome.actions.push(Action::Menu(person.id));
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    outcome.actions.push(Action::Choose(person.id));
                }
            }
        });
    });
    ui.painter()
        .vline(split, area.y_range(), Stroke::new(1.0, look.line));

    let Some(card) = &mut model.card else {
        let at = pos2((split + area.right()) / 2.0, area.center().y);
        ui.painter().text(
            at,
            egui::Align2::CENTER_CENTER,
            i18n("Choose a contact to see their details."),
            look.regular(13.5),
            look.quiet,
        );
        return outcome;
    };
    let left = split + 36.0;
    let right = area.right() - 36.0;
    let top = area.top() + 62.0 + if controls > 0.0 { 4.0 } else { 0.0 };
    avatar(ui, look, pos2(left + 36.0, top + 36.0), 36.0, &card.name);
    let room = right - left - 90.0;
    text(
        ui,
        pos2(left + 90.0, top + 24.0),
        &card.name,
        look.strong(22.0),
        look.ink,
        room,
    );
    text(
        ui,
        pos2(left + 90.0, top + 52.0),
        &card.detail,
        look.regular(13.0),
        look.quiet,
        room,
    );

    let y = top + 92.0;
    let mut x = left;
    let buttons: Vec<(&'static str, String, Action, bool)> = if card.editing {
        vec![
            ("check", i18n("Save"), Action::Save, true),
            ("close", i18n("Cancel"), Action::Cancel, false),
        ]
    } else {
        vec![
            ("mail", i18n("Write"), Action::Write, true),
            ("pen", i18n("Edit"), Action::Edit, false),
            ("delete", i18n("Delete"), Action::Delete, false),
        ]
    };
    for (name, label, action, accent) in buttons {
        let width = ui
            .painter()
            .layout_no_wrap(label.clone(), look.medium(13.5), look.ink)
            .size()
            .x
            + 52.0;
        let rect = Rect::from_min_size(pos2(x, y), vec2(width, 34.0));
        if pill(ui, look, rect, Some(name), &label, accent).clicked() {
            outcome.actions.push(action);
        }
        x += width + 8.0;
    }

    let body = Rect::from_min_max(pos2(left, y + 46.0), pos2(right, area.bottom() - 8.0));
    ui.scope_builder(UiBuilder::new().id_salt("card").max_rect(body), |ui| {
        ui.set_clip_rect(body.expand(2.0));
        ScrollArea::vertical().show(ui, |ui| {
            form::show(ui, look, &mut card.sections, &mut outcome.form);
        });
    });
    outcome
}

/// One line of the address book's list.
pub enum Row {
    /// A person or a group.
    Entry {
        name: String,
        detail: String,
        face: list::Face,
        chosen: bool,
    },
    /// What the lines under it are.
    Heading(String),
    /// A directory that did not answer, and why.
    Failure { name: String, why: String },
    /// Said in place of an empty list.
    Note(String),
}

impl Row {
    /// How tall the line is.
    pub fn height(&self) -> f32 {
        match self {
            Row::Entry { .. } => 52.0,
            Row::Heading(_) => 34.0,
            Row::Failure { .. } => 60.0,
            Row::Note(_) => 64.0,
        }
    }
}

/// Where the lines were drawn, for what asks between frames.
fn placed() -> Id {
    Id::unique("buzon-contact-rows")
}

/// The line drawn at `pos` in the last frame, for what starts a drag on it.
pub fn row_at(ctx: &egui::Context, pos: Pos2) -> Option<usize> {
    ctx.data(|d| {
        d.get_temp::<Vec<(usize, Rect)>>(placed())
            .and_then(|rows| rows.into_iter().find(|(_, r)| r.contains(pos)))
    })
    .map(|(at, _)| at)
}

/// The lines, filling `ui`. A line's id in the actions is its position;
/// `reveal` scrolls to one.
pub fn rows(
    ui: &mut Ui,
    look: &Look,
    lines: &[Row],
    reveal: Option<usize>,
    actions: &mut Vec<list::Action>,
) {
    let body = ui.max_rect();
    let mut tops = Vec::with_capacity(lines.len());
    let total = lines.iter().fold(0.0, |y, line| {
        tops.push(y);
        y + line.height()
    });
    let mut seen = Vec::new();
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            let start = ui.min_rect().top();
            let (left, width) = (ui.min_rect().left(), ui.available_width());
            let first = tops
                .partition_point(|top| *top < viewport.top())
                .saturating_sub(1);
            for (at, line) in lines.iter().enumerate().skip(first) {
                if tops[at] > viewport.bottom() {
                    break;
                }
                let rect =
                    Rect::from_min_size(pos2(left, start + tops[at]), vec2(width, line.height()));
                seen.push((at, rect.intersect(body)));
                contact_row(ui, look, at, rect, line, actions);
            }
            if let Some(at) = reveal.filter(|at| *at < lines.len()) {
                let rect = Rect::from_min_size(
                    pos2(left, start + tops[at]),
                    vec2(width, lines[at].height()),
                );
                ui.scroll_to_rect(rect, None);
            }
        });
    ui.data_mut(|d| d.insert_temp(placed(), seen));
}

fn contact_row(
    ui: &mut Ui,
    look: &Look,
    at: usize,
    rect: Rect,
    line: &Row,
    actions: &mut Vec<list::Action>,
) {
    let inner = rect.shrink2(vec2(8.0, 2.0));
    let wide = inner.width() - 24.0;
    match line {
        Row::Heading(title) => {
            text(
                ui,
                pos2(inner.left() + 12.0, rect.bottom() - 13.0),
                title,
                look.medium(12.0),
                look.quiet,
                wide,
            );
        }
        Row::Note(words) => {
            let galley = ui
                .painter()
                .layout(words.clone(), look.regular(12.5), look.quiet, wide);
            let pos = rect.center() - galley.size() / 2.0;
            ui.painter().galley(pos, galley, look.quiet);
        }
        Row::Failure { name, why } => {
            icon(
                ui.painter(),
                pos2(inner.left() + 28.0, rect.center().y),
                18.0,
                "warning",
                look.accent,
            );
            let x = inner.left() + 56.0;
            text(
                ui,
                pos2(x, inner.top() + 10.0),
                name,
                look.medium(13.0),
                look.ink,
                inner.right() - 12.0 - x,
            );
            paragraph(
                ui,
                pos2(x, inner.top() + 20.0),
                why,
                look.regular(12.0),
                look.quiet,
                vec2(inner.right() - 12.0 - x, 34.0),
            );
        }
        Row::Entry {
            name,
            detail,
            face,
            chosen,
        } => {
            let response = ui.interact(inner, ui.scope_id().with(("contact", at)), Sense::click());
            response.widget_info(|| {
                WidgetInfo::selected(Role::Button, true, *chosen, format!("{name}, {detail}"))
            });
            let radius = CornerRadius::same(12);
            if *chosen {
                ui.painter().rect_filled(inner, radius, look.accent_soft);
            } else if response.hovered() {
                ui.painter().rect_filled(inner, radius, look.hover);
            }
            let item = list::Item {
                sender: name.clone(),
                face: face.clone(),
                ..list::Item::default()
            };
            list::face(ui, look, pos2(inner.left() + 28.0, inner.center().y), &item);
            let x = inner.left() + 56.0;
            let room = inner.right() - 12.0 - x;
            let middle = inner.center().y;
            if detail.is_empty() {
                text(ui, pos2(x, middle), name, look.medium(13.5), look.ink, room);
            } else {
                text(
                    ui,
                    pos2(x, middle - 9.0),
                    name,
                    look.medium(13.5),
                    look.ink,
                    room,
                );
                text(
                    ui,
                    pos2(x, middle + 9.0),
                    detail,
                    look.regular(12.0),
                    look.quiet,
                    room,
                );
            }
            if response.secondary_clicked() {
                if let Some(p) = response.interact_pointer_pos() {
                    actions.push(list::Action::Context(at as u64, p.x, p.y));
                }
            } else if response.clicked() {
                let held = ui.input(|i| i.modifiers);
                actions.push(list::Action::Pick {
                    id: at as u64,
                    toggle: held.command,
                    range: held.shift,
                });
            }
        }
    }
}
