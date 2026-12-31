// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Attachments: every file that came by mail, as a wall of thumbnails.

use buzon_i18n::i18n;
use egui::load::SizedTexture;
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontSelection, Pos2, Rect, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{icon, line, text};
use crate::Icon;

const TILE: f32 = 190.0;
const GAP: f32 = 14.0;
/// The most files put side by side, however wide the window is.
const ACROSS: usize = 8;
/// What the name, sender, subject and date under a picture need.
const CAPTION: f32 = 82.0;
/// How close to the end the wall asks for more.
const AHEAD: f32 = 700.0;

#[derive(Clone)]
pub struct File {
    pub id: u64,
    pub name: String,
    pub sender: String,
    pub subject: String,
    /// Folder, date and size, such as "Inbox · 8 Oct · 2 MB".
    pub meta: String,
    pub icon: Icon,
    /// A picture of the content, when the host made one.
    pub thumbnail: Option<SizedTexture>,
    /// Its bytes are on this computer, so it can be saved and opened at once.
    pub held: bool,
    /// It is being taken off the server.
    pub deleting: bool,
}

pub struct Kind {
    pub name: String,
    pub count: Option<usize>,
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

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Kind(usize),
    Search,
    /// A click: show it here.
    Show(u64),
    /// A double click, or the open button: hand it to its own application.
    OpenExternal(u64),
    Open(u64),
    Save(u64),
    /// Go to the message it came in.
    Message(u64),
    /// A right click, at this point of the area.
    Menu(u64, f32, f32),
    /// The end of what there is is close.
    Near,
}

/// The wall with its heading and search, as the design window shows it.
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

    let y = area.top() + 82.0;
    chips(ui, look, pos2(left, y), &model.kinds, model.kind, actions);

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
    let files = &model.files;
    wall(
        ui,
        look,
        body,
        files.len(),
        TILE,
        &mut |at| files[at].clone(),
        actions,
    );
}

/// The types to show, one chip each, from `start` (left edge, middle).
pub fn chips(
    ui: &mut Ui,
    look: &Look,
    start: Pos2,
    kinds: &[Kind],
    chosen: usize,
    actions: &mut Vec<Action>,
) {
    let (mut x, y) = (start.x, start.y);
    for (i, kind) in kinds.iter().enumerate() {
        let chosen = i == chosen;
        let label = match kind.count {
            Some(count) => format!("{}  {count}", kind.name),
            None => kind.name.clone(),
        };
        let galley = line(ui, &label, look.medium(12.5), look.ink, 220.0);
        let rect = Rect::from_min_size(pos2(x, y - 15.0), vec2(galley.size().x + 28.0, 30.0));
        let response = ui.interact(rect, ui.scope_id().with(("kind", i)), Sense::click());
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, chosen, &label));
        let (fill, ink) = if chosen {
            (look.ink, look.paper)
        } else if response.hovered() || response.has_focus() {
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
}

/// How many go side by side in `room`, none narrower than `narrowest`, and how wide each is.
fn columns(room: f32, narrowest: f32) -> (usize, f32) {
    let across = (((room + GAP) / (narrowest + GAP)).floor() as usize).clamp(1, ACROSS);
    let width = (room - GAP * (across - 1) as f32) / across as f32;
    (across, width.max(1.0))
}

/// The files themselves, `len` of them, asked for only as they come on screen.
pub fn wall(
    ui: &mut Ui,
    look: &Look,
    body: Rect,
    len: usize,
    narrowest: f32,
    file: &mut dyn FnMut(usize) -> File,
    actions: &mut Vec<Action>,
) {
    ui.scope_builder(UiBuilder::new().id_salt("files").max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let room = ui.available_width() - 12.0;
                let (across, width) = columns(room, narrowest);
                let height = (width * 0.75).round() + CAPTION;
                let pitch = height + GAP;
                let rows = len.div_ceil(across);
                let total = (rows as f32 * pitch - GAP).max(0.0);
                ui.set_height(total);
                let start = ui.min_rect().min;
                let first = (viewport.top() / pitch).floor().max(0.0) as usize;
                for row in first..rows {
                    let top = row as f32 * pitch;
                    if top > viewport.bottom() {
                        break;
                    }
                    for column in 0..across {
                        let at = row * across + column;
                        if at >= len {
                            break;
                        }
                        let rect = Rect::from_min_size(
                            start + vec2(column as f32 * (width + GAP), top),
                            Vec2::new(width, height),
                        );
                        tile(ui, look, &file(at), rect, actions);
                    }
                }
                if viewport.bottom() + AHEAD >= total {
                    actions.push(Action::Near);
                }
            });
    });
}

/// The part of a picture that fills `frame` without stretching it.
fn cover(picture: Vec2, frame: Vec2) -> Rect {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if picture.x <= 0.0 || picture.y <= 0.0 || frame.x <= 0.0 || frame.y <= 0.0 {
        return whole;
    }
    let (of_picture, of_frame) = (picture.x / picture.y, frame.x / frame.y);
    if of_picture > of_frame {
        whole.shrink2(vec2((1.0 - of_frame / of_picture) / 2.0, 0.0))
    } else {
        whole.shrink2(vec2(0.0, (1.0 - of_picture / of_frame) / 2.0))
    }
}

fn tile(ui: &mut Ui, look: &Look, file: &File, rect: Rect, actions: &mut Vec<Action>) {
    let sense = if file.deleting {
        Sense::hover()
    } else {
        Sense::click()
    };
    let response = ui.interact(rect, ui.scope_id().with(("file", file.id)), sense);
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            !file.deleting,
            format!("{}, {}", file.name, file.sender),
        )
    });
    let preview = Rect::from_min_max(
        rect.min,
        pos2(rect.right(), rect.top() + (rect.width() * 0.75).round()),
    );
    ui.painter()
        .rect_filled(preview, CornerRadius::same(14), look.sunken);
    match file.thumbnail {
        Some(texture) => {
            egui::Image::new(texture)
                .uv(cover(texture.size, preview.size()))
                .fit_to_exact_size(preview.size())
                .corner_radius(CornerRadius::same(14))
                .paint_at(ui, preview);
        }
        None => icon(ui.painter(), preview.center(), 34.0, file.icon, look.faint),
    }
    let x = rect.left() + 4.0;
    let room = rect.width() - 8.0;
    for (at, (words, font, ink)) in [
        (&file.name, look.medium(12.5), look.ink),
        (&file.sender, look.regular(12.0), look.quiet),
        (&file.subject, look.regular(12.0), look.quiet),
        (&file.meta, look.regular(11.5), look.faint),
    ]
    .into_iter()
    .enumerate()
    {
        let y = preview.bottom() + 16.0 + 18.0 * at as f32;
        text(ui, pos2(x, y), words, font, ink, room);
    }
    if file.deleting {
        ui.painter().rect_filled(
            preview,
            CornerRadius::same(14),
            look.accent.gamma_multiply(0.22),
        );
        ui.painter().text(
            preview.center(),
            Align2::CENTER_CENTER,
            i18n("Deleting…"),
            look.medium(13.0),
            look.ink,
        );
        return;
    }
    // The buttons show over the picture while the pointer or the keyboard is on it.
    let shown = response.contains_pointer() || response.has_focus();
    if shown {
        ui.painter().rect_stroke(
            preview,
            CornerRadius::same(14),
            Stroke::new(2.0, look.accent),
            StrokeKind::Inside,
        );
    }
    if response.secondary_clicked() {
        let at = response.interact_pointer_pos().unwrap_or(rect.center());
        actions.push(Action::Menu(file.id, at.x, at.y));
    }
    let tip = format!("{} — {}", file.name, file.meta);
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    if response.double_clicked() {
        actions.push(Action::OpenExternal(file.id));
    } else if response.clicked() {
        actions.push(Action::Show(file.id));
    }

    let mut buttons: Vec<(&str, String, Action)> =
        vec![("mail", i18n("Go to Message"), Action::Message(file.id))];
    if file.held {
        buttons.push(("open", i18n("Open"), Action::Open(file.id)));
        buttons.push(("download", i18n("Download"), Action::Save(file.id)));
    }
    let mut at = pos2(preview.right() - 20.0, preview.bottom() - 20.0);
    for (name, tip, action) in buttons.into_iter().rev() {
        let id = ui.scope_id().with(("do", file.id, name));
        let over = ui.rect_contains_pointer(Rect::from_center_size(at, Vec2::splat(30.0)));
        if shown || over || ui.memory(|m| m.has_focus(id)) {
            ui.painter()
                .circle_filled(at, 15.0, Color32::from_black_alpha(150));
            let button = ui.interact(
                Rect::from_center_size(at, Vec2::splat(30.0)),
                id,
                Sense::click(),
            );
            button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &tip));
            icon(ui.painter(), at, 15.0, name, Color32::WHITE);
            if button
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip)
                .clicked()
            {
                actions.push(action);
            }
        }
        at.x -= 34.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_fill_the_room_and_stop_at_eight() {
        assert_eq!(columns(190.0, 190.0), (1, 190.0));
        assert_eq!(columns(100.0, 190.0), (1, 100.0));
        assert_eq!(columns(394.0, 190.0), (2, 190.0));
        assert_eq!(columns(10_000.0, 190.0).0, ACROSS);
    }

    #[test]
    fn a_wide_picture_loses_its_sides_and_a_tall_one_its_ends() {
        let wide = cover(vec2(200.0, 100.0), vec2(100.0, 100.0));
        assert_eq!(wide, Rect::from_min_max(pos2(0.25, 0.0), pos2(0.75, 1.0)));
        let tall = cover(vec2(100.0, 200.0), vec2(100.0, 100.0));
        assert_eq!(tall, Rect::from_min_max(pos2(0.0, 0.25), pos2(1.0, 0.75)));
    }
}
