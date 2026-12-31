// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The message list: who, what about, and how it starts. A red dot is new mail.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Rect, Response, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{avatar, icon, icon_button, tag, text, text_right};

pub const WIDTH: f32 = 372.0;
const HEADER: f32 = 62.0;
const ROW: f32 = 78.0;

/// A conversation, or one message when conversations are off.
#[derive(Default)]
pub struct Item {
    pub id: u64,
    pub sender: String,
    pub subject: String,
    pub preview: String,
    pub when: String,
    pub unread: bool,
    pub starred: bool,
    pub attachment: bool,
    pub replied: bool,
    pub forwarded: bool,
    /// Messages in the conversation, shown from two up.
    pub count: usize,
    pub tag: Option<(String, Color32)>,
    /// The colour of its account or category, when rows are marked with it.
    pub edge: Option<Color32>,
    pub chosen: bool,
}

pub struct Day {
    pub name: String,
    pub items: Vec<Item>,
}

#[derive(Default)]
pub struct Model {
    pub title: String,
    pub unread: String,
    pub filtering: bool,
    pub days: Vec<Day>,
    /// What to say when there is nothing to list, and why.
    pub empty: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Open(u64),
    Menu(u64),
    Search,
    Filter,
    ToggleSidebar,
}

pub fn show(ui: &mut Ui, look: &Look, model: &Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    let y = area.top() + HEADER / 2.0;
    if icon_button(
        ui,
        look,
        pos2(area.left() + 27.0, y),
        "sidebar",
        &i18n("Show or hide the sidebar"),
        false,
    )
    .clicked()
    {
        actions.push(Action::ToggleSidebar);
    }
    let x = area.left() + 52.0;
    text(
        ui,
        pos2(x, y - 9.0),
        &model.title,
        look.strong(17.0),
        look.ink,
        220.0,
    );
    text(
        ui,
        pos2(x, y + 11.0),
        &model.unread,
        look.regular(12.0),
        look.quiet,
        220.0,
    );
    if icon_button(
        ui,
        look,
        pos2(area.right() - 27.0, y),
        "filter",
        &i18n("Filters"),
        model.filtering,
    )
    .clicked()
    {
        actions.push(Action::Filter);
    }
    if icon_button(
        ui,
        look,
        pos2(area.right() - 63.0, y),
        "search",
        &i18n("Search…"),
        false,
    )
    .clicked()
    {
        actions.push(Action::Search);
    }

    let body = Rect::from_min_max(pos2(area.left(), area.top() + HEADER), area.max);
    if let Some((title, why)) = &model.empty {
        crate::widgets::empty(ui, look, body, "mail", title, why);
        return;
    }
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for day in &model.days {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                text(
                    ui,
                    pos2(rect.left() + 28.0, rect.center().y + 2.0),
                    &day.name,
                    look.medium(12.0),
                    look.quiet,
                    rect.width() - 40.0,
                );
                for item in &day.items {
                    let response = row(ui, look, item);
                    if response.clicked() {
                        actions.push(Action::Open(item.id));
                    }
                    if response.secondary_clicked() {
                        actions.push(Action::Menu(item.id));
                    }
                }
            }
        });
    });
}

fn row(ui: &mut Ui, look: &Look, item: &Item) -> Response {
    let (outer, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    response.widget_info(|| {
        let mut label = format!("{}, {}, {}", item.sender, item.subject, item.when);
        if item.unread {
            label = format!("{}, {label}", i18n("Unread"));
        }
        WidgetInfo::selected(Role::Button, true, item.chosen, label)
    });
    if !ui.is_rect_visible(outer) {
        return response;
    }
    let rect = outer.shrink2(vec2(8.0, 0.0));
    let radius = CornerRadius::same(12);
    let painter = ui.painter();
    if item.chosen {
        painter.rect_filled(rect, radius, look.accent_soft);
    } else if response.hovered() {
        painter.rect_filled(rect, radius, look.hover);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(2.0, look.accent),
            StrokeKind::Inside,
        );
    }
    if let Some(edge) = item.edge {
        painter.rect_filled(
            Rect::from_min_size(pos2(rect.left(), rect.top() + 14.0), vec2(3.0, ROW - 28.0)),
            CornerRadius::same(2),
            edge,
        );
    }

    let top = rect.top() + 18.0;
    let middle = rect.center().y;
    let bottom = rect.bottom() - 17.0;
    if item.unread {
        painter.circle_filled(pos2(rect.left() + 11.0, top), 4.0, look.accent);
    }
    avatar(
        ui,
        look,
        pos2(rect.left() + 38.0, rect.top() + 28.0),
        16.0,
        &item.sender,
    );

    let x = rect.left() + 64.0;
    let mut end = rect.right() - 12.0;
    end -= text_right(
        ui,
        pos2(end, top),
        &item.when,
        look.regular(11.5),
        look.quiet,
    ) + 8.0;
    for (show, name, ink) in [
        (item.starred, "star", look.accent),
        (item.attachment, "attach", look.faint),
        (item.replied, "reply", look.faint),
        (item.forwarded, "forward", look.faint),
    ] {
        if show {
            icon(ui.painter(), pos2(end - 7.0, top), 13.0, name, ink);
            end -= 19.0;
        }
    }
    let (who, what) = if item.unread {
        (look.strong(14.0), look.medium(13.0))
    } else {
        (look.medium(13.5), look.regular(13.0))
    };
    text(ui, pos2(x, top), &item.sender, who, look.ink, end - x);

    let mut end = rect.right() - 12.0;
    if let Some((name, dot)) = &item.tag {
        end -= tag(ui, look, pos2(end, middle + 1.0), name, *dot) + 6.0;
    }
    let width = text(
        ui,
        pos2(x, middle + 1.0),
        &item.subject,
        what,
        look.ink,
        end - x - 26.0,
    );
    if item.count > 1 {
        text(
            ui,
            pos2(x + width + 8.0, middle + 1.0),
            &item.count.to_string(),
            look.medium(11.5),
            look.faint,
            24.0,
        );
    }
    text(
        ui,
        pos2(x, bottom + 1.0),
        &item.preview,
        look.regular(12.5),
        look.quiet,
        rect.right() - 12.0 - x,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}
