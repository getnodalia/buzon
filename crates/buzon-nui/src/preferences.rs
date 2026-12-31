// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The Preferences window: its pages at the left, the chosen page at the right,
//! and a search that looks through all of them. An account's settings are the
//! same window with the account's own pages.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, CornerRadius, CursorIcon, FontSelection, Rect, Role, ScrollArea, Sense, TextEdit,
    Ui, UiBuilder, WidgetInfo,
};

use crate::form;
use crate::look::Look;
use crate::widgets::{icon, icon_button, text};
use crate::Icon;

pub const SIZE: egui::Vec2 = vec2(880.0, 660.0);
const NAV: f32 = 220.0;

pub struct Page {
    pub id: u64,
    pub name: String,
    pub icon: Icon,
}

/// A line of the list of pages.
pub enum Nav<'a> {
    Heading(&'a str),
    Page { id: u64, name: &'a str, icon: Icon },
}

impl<'a> Nav<'a> {
    fn page(page: &'a Page) -> Self {
        Self::Page {
            id: page.id,
            name: &page.name,
            icon: page.icon,
        }
    }
}

pub struct Model {
    /// "Preferences", or the name of the account being set up.
    pub title: String,
    pub pages: Vec<Page>,
    pub current: u64,
    pub search: String,
    pub sections: Vec<form::Section>,
}

#[derive(Default)]
pub struct Outcome {
    pub page: Option<u64>,
    pub searched: bool,
    pub close: bool,
    pub form: form::Outcome,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model) -> Outcome {
    let mut outcome = Outcome::default();
    let area = ui.max_rect();
    ui.painter()
        .rect_filled(area, CornerRadius::same(20), look.paper);
    let nav = Rect::from_min_max(area.min, pos2(area.left() + NAV, area.bottom()));
    ui.painter().rect_filled(
        nav,
        CornerRadius {
            nw: 20,
            sw: 20,
            ne: 0,
            se: 0,
        },
        look.window,
    );

    text(
        ui,
        pos2(nav.left() + 20.0, nav.top() + 30.0),
        &model.title,
        look.strong(16.0),
        look.ink,
        NAV - 30.0,
    );
    let field = Rect::from_min_max(
        pos2(nav.left() + 12.0, nav.top() + 56.0),
        pos2(nav.right() - 12.0, nav.top() + 90.0),
    );
    ui.painter()
        .rect_filled(field, CornerRadius::same(17), look.paper);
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
    ui.scope_builder(UiBuilder::new().id_salt("search").max_rect(inner), |ui| {
        let response = ui.add(
            TextEdit::singleline(&mut model.search)
                .frame(egui::Frame::NONE)
                .hint_text(i18n("Search…"))
                .font(FontSelection::FontId(look.regular(13.0)))
                .desired_width(f32::INFINITY),
        );
        outcome.searched = response.changed();
    });

    let list = Rect::from_min_max(
        pos2(nav.left() + 10.0, field.bottom() + 10.0),
        pos2(nav.right() - 10.0, nav.bottom() - 8.0),
    );
    let entries: Vec<Nav> = model.pages.iter().map(Nav::page).collect();
    ui.scope_builder(UiBuilder::new().id_salt("pages").max_rect(list), |ui| {
        ui.set_clip_rect(list);
        if let Some(page) = page_list(ui, look, &entries, model.current) {
            outcome.page = Some(page);
        }
    });

    if icon_button(
        ui,
        look,
        pos2(area.right() - 28.0, area.top() + 28.0),
        "close",
        &i18n("Close"),
        false,
    )
    .clicked()
    {
        outcome.close = true;
    }
    let name = model
        .pages
        .iter()
        .find(|p| p.id == model.current)
        .map_or("", |p| p.name.as_str());
    text(
        ui,
        pos2(nav.right() + 28.0, area.top() + 30.0),
        name,
        look.strong(20.0),
        look.ink,
        area.width() - NAV - 90.0,
    );
    let body = Rect::from_min_max(
        pos2(nav.right() + 24.0, area.top() + 56.0),
        pos2(area.right() - 8.0, area.bottom() - 8.0),
    );
    ui.scope_builder(
        UiBuilder::new()
            .id_salt(("page", model.current))
            .max_rect(body),
        |ui| {
            ui.set_clip_rect(body);
            ScrollArea::vertical().show(ui, |ui| {
                let width = ui.available_width() - 16.0;
                ui.allocate_ui(vec2(width, 0.0), |ui| {
                    ui.set_width(width);
                    form::show(ui, look, &mut model.sections, &mut outcome.form);
                });
            });
        },
    );
    outcome
}

/// The pages, under their headings, with `current` marked. Returns the one picked.
pub fn page_list(ui: &mut Ui, look: &Look, entries: &[Nav<'_>], current: u64) -> Option<u64> {
    let mut picked = None;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for entry in entries {
                match *entry {
                    Nav::Heading(words) => {
                        let (rect, _) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                        text(
                            ui,
                            pos2(rect.left() + 10.0, rect.bottom() - 12.0),
                            words,
                            look.medium(12.0),
                            look.quiet,
                            rect.width() - 16.0,
                        );
                    }
                    Nav::Page {
                        id,
                        name,
                        icon: drawing,
                    } => {
                        if page_row(ui, look, name, drawing, id == current) {
                            picked = Some(id);
                        }
                    }
                }
            }
        });
    picked
}

fn page_row(ui: &mut Ui, look: &Look, name: &str, drawing: Icon, chosen: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, name));
    if chosen {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(16), look.paper);
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(16),
            look.window.lerp_to_gamma(look.ink, 0.06),
        );
    }
    let y = rect.center().y;
    let ink = if chosen { look.accent } else { look.quiet };
    icon(
        ui.painter(),
        pos2(rect.left() + 18.0, y),
        16.0,
        drawing,
        ink,
    );
    let font = if chosen {
        look.medium(13.5)
    } else {
        look.regular(13.5)
    };
    text(
        ui,
        pos2(rect.left() + 36.0, y),
        name,
        font,
        look.ink,
        rect.width() - 42.0,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
