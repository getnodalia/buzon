// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! About Buzón: the page every Nodalia app shows, and the credits behind it.
//! The people whose code and translations Buzón carries are always listed.

use buzon_i18n::{i18n, i18n_f};
use egui::{
    pos2, vec2, CornerRadius, CursorIcon, Rect, Role, ScrollArea, Sense, TextureId, Ui, UiBuilder,
    WidgetInfo,
};
use nodalia_theme::about::{self, Info, Link};
use nodalia_theme::creator;

use crate::look::{self, Look};
use crate::widgets::{avatar, icon, icon_button, text};

pub const SIZE: egui::Vec2 = vec2(460.0, 560.0);

pub struct Person {
    pub name: String,
    /// What they did, or the language they translated.
    pub note: String,
    pub url: String,
}

pub struct Model {
    pub version: String,
    /// The app's icon, as the person picked it.
    pub mark: Option<TextureId>,
    /// Showing the credits rather than the front page.
    pub credits: bool,
    pub contributors: Vec<Person>,
    pub translators: Vec<Person>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Open(String),
    Close,
    Credits,
    Back,
    WhatsNew,
}

pub fn show(ui: &mut Ui, look: &Look, model: &Model, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    ui.painter()
        .rect_filled(area, CornerRadius::same(20), look.paper);
    let shared = creator::Look::new(look.palette)
        .strong_family(egui::FontFamily::Name(look::STRONG.into()))
        .medium_family(egui::FontFamily::Name(look::MEDIUM.into()));
    let inner = area.shrink(20.0);
    if model.credits {
        credits(ui, look, model, inner, actions);
        return;
    }
    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
        let title = i18n("About Buzón");
        if about::heading(ui, &shared, &title, ui.scope_id().with("close")).closed {
            actions.push(Action::Close);
        }
        let links = [
            Link {
                label: &i18n("Website"),
                url: "https://getnodalia.com",
            },
            Link {
                label: &i18n("Source Code"),
                url: "https://github.com/getnodalia/buzon",
            },
            Link {
                label: &i18n("Report an Issue"),
                url: "https://github.com/getnodalia/buzon/issues",
            },
            Link {
                label: &i18n("What's New"),
                url: "whats-new",
            },
            Link {
                label: &i18n("Credits"),
                url: "credits",
            },
        ];
        let version = i18n_f("Version {version}", &[("version", &model.version)]);
        let tagline = i18n("Mail for the Nodalia suite.");
        let suite = i18n("Part of Nodalia");
        let info = Info {
            name: "Buzón",
            version: &version,
            tagline: &tagline,
            suite: &suite,
            links: &links,
            footer: "AGPL-3.0-or-later",
        };
        let page = about::page(ui, &shared, &info, |ui, rect| match model.mark {
            Some(mark) => egui::Image::new((mark, rect.size())).paint_at(ui, rect),
            None => {
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(24), look.accent);
                icon(ui.painter(), rect.center(), 56.0, "mail", look.on_accent);
            }
        });
        if let Some(link) = page.picked.and_then(|i| links.get(i)) {
            actions.push(match link.url {
                "credits" => Action::Credits,
                "whats-new" => Action::WhatsNew,
                url => Action::Open(url.to_owned()),
            });
        }
    });
}

fn credits(ui: &mut Ui, look: &Look, model: &Model, inner: Rect, actions: &mut Vec<Action>) {
    let y = inner.top() + 16.0;
    if icon_button(
        ui,
        look,
        pos2(inner.left() + 16.0, y),
        "arrow-left",
        &i18n("Back"),
        false,
    )
    .clicked()
    {
        actions.push(Action::Back);
    }
    text(
        ui,
        pos2(inner.left() + 44.0, y),
        &i18n("Credits"),
        look.strong(15.0),
        look.ink,
        200.0,
    );
    if icon_button(
        ui,
        look,
        pos2(inner.right() - 16.0, y),
        "close",
        &i18n("Close"),
        false,
    )
    .clicked()
    {
        actions.push(Action::Close);
    }
    let body = Rect::from_min_max(pos2(inner.left(), y + 28.0), inner.max);
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (title, people) in [
                (i18n("Code by"), &model.contributors),
                (i18n("Translated by"), &model.translators),
            ] {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                text(
                    ui,
                    pos2(rect.left() + 4.0, rect.center().y),
                    &title,
                    look.strong(13.0),
                    look.ink,
                    rect.width(),
                );
                for person in people {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
                    response.widget_info(|| {
                        WidgetInfo::labeled(
                            Role::Link,
                            true,
                            format!("{}, {}", person.name, person.note),
                        )
                    });
                    if response.hovered() || response.has_focus() {
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(12), look.hover);
                    }
                    avatar(
                        ui,
                        look,
                        pos2(rect.left() + 22.0, rect.center().y),
                        14.0,
                        &person.name,
                    );
                    let x = rect.left() + 46.0;
                    text(
                        ui,
                        pos2(x, rect.center().y - 8.0),
                        &person.name,
                        look.medium(13.0),
                        look.ink,
                        rect.width() - 60.0,
                    );
                    text(
                        ui,
                        pos2(x, rect.center().y + 9.0),
                        &person.note,
                        look.regular(12.0),
                        look.quiet,
                        rect.width() - 60.0,
                    );
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        actions.push(Action::Open(person.url.clone()));
                    }
                }
            }
        });
    });
}
