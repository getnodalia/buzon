// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The few pieces every view is made of.

use egui::epaint::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Painter, Pos2, Rect,
    Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};
use nodalia_theme::icons;

use crate::look::Look;

/// The name of a Nodalia Design icon.
pub type Icon = &'static str;

/// Whether there is a drawing by this name; [`icon`] draws nothing otherwise.
pub fn has_icon(name: Icon) -> bool {
    name == "menu" || icons::get(name).is_some() || icons::suite::get(name).is_some()
}

pub(crate) fn icon(painter: &Painter, center: Pos2, size: f32, name: Icon, ink: Color32) {
    // Nodalia's system icons: the suite drawing in `ink`, with its node in the
    // accent. In any other colour (a chosen row, a filled button) it is all one.
    let accent = painter
        .ctx()
        .global_style()
        .visuals
        .text_cursor
        .stroke
        .color;
    let rect = Rect::from_center_size(center, vec2(size, size));
    if name == "menu" {
        menu_icon(painter, rect, ink, accent);
    } else if let Some(found) = icons::get(name) {
        icons::suite::paint_tool(painter, rect, found, ink, accent);
    } else if let Some(drawing) = icons::suite::get(name) {
        icons::suite::paint_drawing(painter, rect, drawing, ink, accent);
    }
}

/// The system set's menu, which the suite drawings leave to the desktop: three
/// bars, the last one carrying the colour.
fn menu_icon(painter: &Painter, rect: Rect, ink: Color32, accent: Color32) {
    let unit = rect.width() / 24.0;
    for (y, colour) in [(5.5, ink), (12.0, ink), (18.5, accent)] {
        let bar = Rect::from_min_max(
            rect.min + vec2(2.0, y - 1.3) * unit,
            rect.min + vec2(22.0, y + 1.3) * unit,
        );
        painter.rect_filled(bar, CornerRadius::same(2), colour);
    }
}

/// One line of text, cut with an ellipsis at `width`.
pub(crate) fn line(
    ui: &Ui,
    text: &str,
    font: FontId,
    ink: Color32,
    width: f32,
) -> std::sync::Arc<Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat::simple(font, ink));
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Paints text from `top_left`, wrapped within `size` and cut with an ellipsis.
pub(crate) fn paragraph(
    ui: &Ui,
    top_left: Pos2,
    text: &str,
    font: FontId,
    ink: Color32,
    size: Vec2,
) {
    let line_height = font.size * 1.35;
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat::simple(font, ink));
    job.wrap.max_width = size.x.max(0.0);
    job.wrap.max_rows = (size.y / line_height).floor().max(1.0) as usize;
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(top_left, galley, ink);
}

/// Paints one line with its left middle at `at` and says how wide it came out.
pub(crate) fn text(ui: &Ui, at: Pos2, text: &str, font: FontId, ink: Color32, width: f32) -> f32 {
    let galley = line(ui, text, font, ink, width);
    let size = galley.size();
    ui.painter()
        .galley(pos2(at.x, at.y - size.y / 2.0), galley, ink);
    size.x
}

/// Paints one line with its right middle at `at` and says how wide it came out.
pub(crate) fn text_right(ui: &Ui, at: Pos2, text: &str, font: FontId, ink: Color32) -> f32 {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    let size = galley.size();
    ui.painter()
        .galley(pos2(at.x - size.x, at.y - size.y / 2.0), galley, ink);
    size.x
}

/// A round control with only an icon, named for screen readers and tooltips.
pub(crate) fn icon_button(
    ui: &mut Ui,
    look: &Look,
    center: Pos2,
    name: Icon,
    label: &str,
    on: bool,
) -> Response {
    let id = ui.scope_id().with(("icon", label));
    icon_button_as(ui, look, id, center, name, label, on)
}

/// [`icon_button`] for one that repeats on screen, told apart by `id`.
pub(crate) fn icon_button_as(
    ui: &mut Ui,
    look: &Look,
    id: Id,
    center: Pos2,
    name: Icon,
    label: &str,
    on: bool,
) -> Response {
    let rect = Rect::from_center_size(center, vec2(34.0, 34.0));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    let painter = ui.painter();
    if on {
        painter.circle_filled(center, 17.0, look.accent_soft);
    } else if response.hovered() || response.has_focus() {
        painter.circle_filled(center, 17.0, look.hover);
    }
    if response.has_focus() {
        painter.circle_stroke(center, 17.0, Stroke::new(2.0, look.accent));
    }
    let ink = if on { look.accent } else { look.quiet };
    icon(painter, center, 18.0, name, ink);
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

/// A pill with a word, and an icon before it. The accent one is the screen's main action.
pub(crate) fn pill(
    ui: &mut Ui,
    look: &Look,
    rect: Rect,
    name: Option<Icon>,
    label: &str,
    accent: bool,
) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(("pill", label)), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let painter = ui.painter();
    let (mut fill, ink) = if accent {
        (look.accent, look.on_accent)
    } else {
        (look.sunken, look.ink)
    };
    if response.hovered() {
        fill = fill.lerp_to_gamma(look.ink, 0.08);
    }
    let radius = CornerRadius::same((rect.height() / 2.0) as u8);
    painter.rect_filled(rect, radius, fill);
    if response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            radius,
            Stroke::new(2.0, look.accent),
            StrokeKind::Outside,
        );
    }
    let galley = painter.layout_no_wrap(label.to_owned(), look.medium(13.5), ink);
    let icon_width = if name.is_some() { 24.0 } else { 0.0 };
    let left = rect.center().x - (galley.size().x + icon_width) / 2.0;
    if let Some(name) = name {
        icon(painter, pos2(left + 8.0, rect.center().y), 16.0, name, ink);
    }
    painter.galley(
        pos2(left + icon_width, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The colours initials sit on: muted, so that red stays the only signal.
const FACES: [(u8, u8, u8); 6] = [
    (0x4F, 0x6D, 0x8F),
    (0x6B, 0x5B, 0x8A),
    (0x3F, 0x7A, 0x6C),
    (0x8A, 0x6A, 0x45),
    (0x86, 0x52, 0x6B),
    (0x55, 0x64, 0x72),
];

/// A person as their initials, on a colour that follows their name.
pub(crate) fn avatar(ui: &Ui, look: &Look, center: Pos2, radius: f32, name: &str) {
    let seed = name
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let (r, g, b) = FACES[seed % FACES.len()];
    avatar_in(ui, look, center, radius, name, Color32::from_rgb(r, g, b));
}

/// [`avatar`] in a colour of the caller's choosing.
pub(crate) fn avatar_in(
    ui: &Ui,
    look: &Look,
    center: Pos2,
    radius: f32,
    name: &str,
    fill: Color32,
) {
    ui.painter().circle_filled(center, radius, fill);
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        initials,
        look.strong(radius * 0.8),
        Color32::WHITE,
    );
}

/// A label or a tag: its colour as a dot, its name beside it. Returns its width.
pub(crate) fn tag_width(ui: &Ui, look: &Look, name: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(name.to_owned(), look.medium(11.5), look.quiet)
        .size()
        .x
        + 26.0
}

pub(crate) fn tag(ui: &Ui, look: &Look, right_middle: Pos2, name: &str, dot: Color32) -> f32 {
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_owned(), look.medium(11.5), look.quiet);
    let width = galley.size().x + 26.0;
    let rect = Rect::from_min_size(
        pos2(right_middle.x - width, right_middle.y - 9.0),
        vec2(width, 18.0),
    );
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), look.sunken);
    ui.painter()
        .circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.5, dot);
    ui.painter().galley(
        pos2(rect.left() + 19.0, rect.center().y - galley.size().y / 2.0),
        galley,
        look.quiet,
    );
    width
}

/// Nothing to show: what that means and what to do about it.
pub(crate) fn empty(ui: &Ui, look: &Look, area: Rect, name: Icon, title: &str, why: &str) {
    let at = area.center();
    ui.painter()
        .circle_filled(pos2(at.x, at.y - 44.0), 32.0, look.sunken);
    icon(
        ui.painter(),
        pos2(at.x, at.y - 44.0),
        28.0,
        name,
        look.quiet,
    );
    for (text, font, ink, dy) in [
        (title, look.strong(15.0), look.ink, 8.0),
        (why, look.regular(13.0), look.quiet, 32.0),
    ] {
        ui.painter().text(
            pos2(at.x, at.y + dy),
            Align2::CENTER_CENTER,
            text,
            font,
            ink,
        );
    }
}
