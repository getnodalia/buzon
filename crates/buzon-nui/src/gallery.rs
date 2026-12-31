// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Attachments: every file that came by mail, as a wall of thumbnails.

use buzon_i18n::i18n;
use egui::{
    pos2, vec2, Align2, CornerRadius, CursorIcon, FontSelection, Rect, Role, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, TextureId, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{icon, line, text};
use crate::Icon;

const TILE: f32 = 190.0;

pub struct File {
    pub id: u64,
    pub name: String,
    pub sender: String,
    /// Date and size, such as "8 Oct · 2 MB".
    pub meta: String,
    pub icon: Icon,
    /// A picture of the content, when the host made one.
    pub thumbnail: Option<TextureId>,
}

pub struct Kind {
    pub name: String,
    pub count: usize,
}

#[derive(Default)]
pub struct Model {
    pub title: String,
    pub total: String,
    pub search: String,
    pub kinds: Vec<Kind>,
    pub kind: usize,
    pub files: Vec<File>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Kind(usize),
    Search,
    Open(u64),
    Save(u64),
    Menu(u64),
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model, controls: f32, actions: &mut Vec<Action>) {
    let area = ui.max_rect();
    let left = area.left() + 24.0;
    let y = area.top() + 31.0;
    text(
        ui,
        pos2(left, y - 9.0),
        &model.title,
        look.strong(17.0),
        look.ink,
        260.0,
    );
    text(
        ui,
        pos2(left, y + 11.0),
        &model.total,
        look.regular(12.0),
        look.quiet,
        260.0,
    );

    let right = area.right() - controls - 24.0;
    let field = Rect::from_min_max(pos2(right - 260.0, y - 17.0), pos2(right, y + 17.0));
    ui.painter()
        .rect_filled(field, CornerRadius::same(17), look.sunken);
    icon(
        ui.painter(),
        pos2(field.left() + 17.0, y),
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
            actions.push(Action::Search);
        }
    });

    let mut x = left;
    let y = area.top() + 82.0;
    for (i, kind) in model.kinds.iter().enumerate() {
        let chosen = i == model.kind;
        let label = format!("{}  {}", kind.name, kind.count);
        let galley = line(ui, &label, look.medium(12.5), look.ink, 220.0);
        let rect = Rect::from_min_size(pos2(x, y - 15.0), vec2(galley.size().x + 28.0, 30.0));
        let response = ui.interact(rect, ui.scope_id().with(("kind", i)), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, &label));
        let (fill, ink) = if chosen {
            (look.ink, look.paper)
        } else if response.hovered() {
            (look.sunken.lerp_to_gamma(look.ink, 0.08), look.ink)
        } else {
            (look.sunken, look.ink)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(15), fill);
        let galley = line(ui, &label, look.medium(12.5), ink, 220.0);
        ui.painter().galley(
            pos2(rect.left() + 14.0, y - galley.size().y / 2.0),
            galley,
            ink,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::Kind(i));
        }
        x = rect.right() + 8.0;
    }

    let body = Rect::from_min_max(
        pos2(left, y + 28.0),
        pos2(area.right() - 8.0, area.bottom() - 8.0),
    );
    if model.files.is_empty() {
        ui.painter().text(
            body.center(),
            Align2::CENTER_CENTER,
            i18n("No Attachments"),
            look.regular(13.5),
            look.quiet,
        );
        return;
    }
    ui.scope_builder(UiBuilder::new().id_salt("files").max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical().show(ui, |ui| {
            let room = ui.available_width() - 12.0;
            let across = ((room + 12.0) / (TILE + 12.0)).floor().max(1.0) as usize;
            let width = (room - 12.0 * (across - 1) as f32) / across as f32;
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            for row in model.files.chunks(across) {
                ui.horizontal(|ui| {
                    for file in row {
                        tile(ui, look, file, width, actions);
                    }
                });
            }
        });
    });
}

fn tile(ui: &mut Ui, look: &Look, file: &File, width: f32, actions: &mut Vec<Action>) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 180.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            true,
            format!("{}, {}", file.name, file.sender),
        )
    });
    let preview = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 116.0));
    ui.painter()
        .rect_filled(preview, CornerRadius::same(14), look.sunken);
    match file.thumbnail {
        Some(texture) => {
            egui::Image::new((texture, preview.size()))
                .corner_radius(CornerRadius::same(14))
                .paint_at(ui, preview);
        }
        None => icon(ui.painter(), preview.center(), 34.0, file.icon, look.faint),
    }
    if response.hovered() || response.has_focus() {
        ui.painter().rect_stroke(
            preview,
            CornerRadius::same(14),
            Stroke::new(2.0, look.accent),
            StrokeKind::Inside,
        );
    }
    let x = rect.left() + 4.0;
    let room = width - 40.0;
    text(
        ui,
        pos2(x, rect.top() + 132.0),
        &file.name,
        look.medium(12.5),
        look.ink,
        room,
    );
    text(
        ui,
        pos2(x, rect.top() + 150.0),
        &file.sender,
        look.regular(12.0),
        look.quiet,
        room,
    );
    text(
        ui,
        pos2(x, rect.top() + 168.0),
        &file.meta,
        look.regular(11.5),
        look.faint,
        room,
    );
    let save = pos2(rect.right() - 16.0, rect.top() + 142.0);
    let id = ui.scope_id().with(("save", file.id));
    if crate::widgets::icon_button_as(ui, look, id, save, "download", &i18n("Save"), false)
        .clicked()
    {
        actions.push(Action::Save(file.id));
    }
    if response.secondary_clicked() {
        actions.push(Action::Menu(file.id));
    }
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::Open(file.id));
    }
}
