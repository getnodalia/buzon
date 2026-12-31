// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The message list: who, what about, and how it starts. A red dot is new mail.

use buzon_i18n::{i18n, ni18n_f};
use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Role,
    ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{avatar, avatar_in, icon, icon_button, paragraph, tag, text, text_right};

pub const WIDTH: f32 = 372.0;
const HEADER: f32 = 62.0;
const ROW: f32 = 78.0;
/// A read receipt that came back.
const RECEIVED: Color32 = Color32::from_rgb(0x2e, 0x9e, 0x50);
/// Each further line of the message's text.
const LINE: f32 = 17.0;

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
    /// A reply listed under its conversation.
    pub child: bool,
    /// The conversation can be opened out in the list: `Some(open)`.
    pub folds: Option<bool>,
    /// What the circle beside it shows.
    pub face: Face,
    /// Marked important: `Some(true)` high, `Some(false)` low.
    pub importance: Option<bool>,
    /// A read receipt was asked for, and whether one came back.
    pub receipt: Option<bool>,
    /// The colour that washes the row, when rows are tinted by their tag.
    pub tint: Option<Color32>,
    /// The new-mail dot marks the message read.
    pub markable: bool,
}

/// What stands for who sent it.
#[derive(Default, Clone)]
pub enum Face {
    /// Initials of the sender.
    #[default]
    Initials,
    /// Initials of this name, where it is not the whole sender line.
    Named(String),
    /// One of your own mailboxes' emoji on its colour.
    Emoji(String, Color32),
    /// A contact's photo, a Gravatar or the domain's icon.
    Picture(egui::TextureHandle),
    /// Circles are switched off.
    Hidden,
    /// Several people, as one.
    Group,
}

pub struct Search {
    pub query: String,
    /// Where it looks, such as "This folder".
    pub scope: String,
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
    /// The search field, while searching.
    pub search: Option<Search>,
    /// How many rows are selected together, from two up.
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Open(u64),
    Menu(u64),
    /// Clicked, with what was held: `toggle` adds or takes the row out of the
    /// selection, `range` selects up to it.
    Pick {
        id: u64,
        toggle: bool,
        range: bool,
    },
    /// Double clicked.
    Activate(u64),
    /// Its menu was asked for, at this point of the view.
    Context(u64, f32, f32),
    /// The conversation was opened out or closed.
    Fold(u64),
    /// The new-mail dot was clicked.
    ReadDot(u64),
    Search,
    Filter,
    ToggleSidebar,
    Query,
    Scope,
    CloseSearch,
    ClearSelection,
    MarkRead,
    Archive,
    MoveTo,
    Delete,
}

pub fn show(ui: &mut Ui, look: &Look, model: &mut Model, actions: &mut Vec<Action>) {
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

    let mut top = area.top() + HEADER;
    if let Some(search) = &mut model.search {
        search_field(ui, look, area, top, search, actions);
        top += 44.0;
    }
    let foot = if model.selected > 1 { 56.0 } else { 0.0 };
    let body = Rect::from_min_max(
        pos2(area.left(), top),
        pos2(area.right(), area.bottom() - foot),
    );
    if model.selected > 1 {
        selection_bar(ui, look, area, model.selected, actions);
    }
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
                    let response = row(ui, look, item, 1).0;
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

fn search_field(
    ui: &mut Ui,
    look: &Look,
    area: Rect,
    top: f32,
    search: &mut Search,
    actions: &mut Vec<Action>,
) {
    let field = Rect::from_min_max(
        pos2(area.left() + 12.0, top),
        pos2(area.right() - 12.0, top + 34.0),
    );
    ui.painter()
        .rect_filled(field, CornerRadius::same(17), look.sunken);
    let y = field.center().y;
    icon(
        ui.painter(),
        pos2(field.left() + 17.0, y),
        14.0,
        "search",
        look.quiet,
    );
    let close = pos2(field.right() - 17.0, y);
    let scope = crate::widgets::line(ui, &search.scope, look.medium(12.0), look.quiet, 130.0);
    let scope_at = pos2(close.x - 18.0 - scope.size().x, y - scope.size().y / 2.0);
    let scope_rect = Rect::from_min_size(scope_at, scope.size()).expand2(vec2(6.0, 6.0));
    ui.painter().galley(scope_at, scope, look.quiet);
    let inner = Rect::from_min_max(
        pos2(field.left() + 32.0, field.top() + 9.0),
        pos2(scope_rect.left() - 4.0, field.bottom() - 4.0),
    );
    ui.scope_builder(UiBuilder::new().id_salt("query").max_rect(inner), |ui| {
        let response = ui.add(
            egui::TextEdit::singleline(&mut search.query)
                .frame(egui::Frame::NONE)
                .hint_text(i18n("Search…"))
                .font(egui::FontSelection::FontId(look.regular(13.0)))
                .desired_width(f32::INFINITY),
        );
        if response.changed() {
            actions.push(Action::Query);
        }
    });
    if ui
        .interact(scope_rect, ui.scope_id().with("scope"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(i18n("What this searches"))
        .clicked()
    {
        actions.push(Action::Scope);
    }
    icon(ui.painter(), close, 12.0, "close", look.quiet);
    let response = ui.interact(
        Rect::from_center_size(close, vec2(24.0, 24.0)),
        ui.scope_id().with("end-search"),
        Sense::click(),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, i18n("Close")));
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::CloseSearch);
    }
}

/// What can be done with several messages at once.
fn selection_bar(ui: &mut Ui, look: &Look, area: Rect, selected: usize, actions: &mut Vec<Action>) {
    let bar = Rect::from_min_max(
        pos2(area.left() + 10.0, area.bottom() - 52.0),
        pos2(area.right() - 10.0, area.bottom() - 8.0),
    );
    ui.painter()
        .rect_filled(bar, CornerRadius::same(22), look.sunken);
    let y = bar.center().y;
    let count = ni18n_f(
        "{n} selected",
        "{n} selected",
        selected as u32,
        &[("n", &selected.to_string())],
    );
    text(
        ui,
        pos2(bar.left() + 16.0, y),
        &count,
        look.medium(13.0),
        look.ink,
        140.0,
    );
    let mut x = bar.right() - 24.0;
    for (name, label, action) in [
        ("close", i18n("Clear selection"), Action::ClearSelection),
        ("delete", i18n("Delete"), Action::Delete),
        ("folder", i18n("Move To…"), Action::MoveTo),
        ("archive", i18n("Archive"), Action::Archive),
        ("mail", i18n("Mark as Read"), Action::MarkRead),
    ] {
        let id = ui.scope_id().with(("selection", name));
        if crate::widgets::icon_button_as(ui, look, id, pos2(x, y), name, &label, false).clicked() {
            actions.push(action);
        }
        x -= 36.0;
    }
}

/// Rows whose items are only asked for when they are seen, so a folder of any
/// size is one list.
pub struct Rows<'a> {
    pub len: usize,
    /// Headings, as the row each stands above and its name, in row order.
    pub heads: &'a [(usize, String)],
    /// A row to bring into view.
    pub reveal: Option<usize>,
    /// Lines of the message's text under its subject.
    pub lines: u8,
}

/// Where the list is scrolled to.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scrolled {
    pub offset: f32,
    pub page: f32,
    pub total: f32,
}

const GAP: f32 = 2.0;
const HEAD: f32 = 28.0;

/// The top of row `at`, from the top of the list.
fn top_of(rows: &Rows, at: usize) -> f32 {
    let heads = rows.heads.partition_point(|(row, _)| *row <= at);
    at as f32 * (height(rows.lines) + GAP) + heads as f32 * HEAD
}

/// How tall a row is with `lines` lines of the message's text.
fn height(lines: u8) -> f32 {
    match lines {
        0 => ROW - 18.0,
        n => ROW + f32::from(n - 1) * LINE,
    }
}

/// The row drawn at `pos` in the last frame, for what starts a drag on it.
pub fn row_at(ctx: &egui::Context, pos: Pos2) -> Option<u64> {
    ctx.data(|d| {
        d.get_temp::<Vec<Placed>>(placed())
            .and_then(|rows| rows.into_iter().find(|r| r.rect.contains(pos)))
    })
    .map(|r| r.id)
}

/// Whether row `id` was drawn whole in the last frame.
pub fn seen(ctx: &egui::Context, id: u64) -> bool {
    ctx.data(|d| {
        d.get_temp::<Vec<Placed>>(placed())
            .is_some_and(|rows| rows.iter().any(|r| r.id == id && r.whole))
    })
}

/// Where a row was drawn, for what asks between frames.
#[derive(Clone, Copy)]
struct Placed {
    id: u64,
    rect: Rect,
    whole: bool,
}

fn placed() -> Id {
    Id::unique("buzon-list-rows")
}

/// The rows alone, filling `ui`: the header, the search field and the bar for
/// several rows are the caller's. A row's id is its position.
pub fn rows(
    ui: &mut Ui,
    look: &Look,
    list: &Rows,
    item: impl Fn(usize) -> Option<Item>,
    actions: &mut Vec<Action>,
) -> Scrolled {
    let body = ui.max_rect();
    let tall = height(list.lines);
    let total = match list.len {
        0 => 0.0,
        len => top_of(list, len - 1) + tall,
    };
    let mut seen = Vec::new();
    let area = ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            ui.set_height(total);
            let start = ui.min_rect().top();
            let (left, width) = (ui.min_rect().left(), ui.available_width());
            // The first row still in sight: the last whose top is above it.
            let mut low = 0;
            let mut high = list.len;
            while low < high {
                let mid = (low + high) / 2;
                if top_of(list, mid) + tall < viewport.top() {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            for at in low..list.len {
                let y = top_of(list, at);
                if y - HEAD > viewport.bottom() {
                    break;
                }
                if let Ok(head) = list.heads.binary_search_by_key(&at, |(row, _)| *row) {
                    text(
                        ui,
                        pos2(left + 28.0, start + y - HEAD / 2.0),
                        &list.heads[head].1,
                        look.medium(12.0),
                        look.quiet,
                        width - 40.0,
                    );
                }
                let Some(item) = item(at) else { continue };
                let rect = Rect::from_min_size(pos2(left, start + y), vec2(width, tall));
                let shown = rect.intersect(body);
                seen.push(Placed {
                    id: at as u64,
                    rect: shown,
                    whole: shown.height() >= tall - 1.0,
                });
                let (response, dot, chevron) = ui
                    .scope_builder(UiBuilder::new().id_salt(at).max_rect(rect), |ui| {
                        row(ui, look, &item, list.lines)
                    })
                    .inner;
                let id = at as u64;
                if response.secondary_clicked() {
                    if let Some(p) = response.interact_pointer_pos() {
                        actions.push(Action::Context(id, p.x, p.y));
                    }
                }
                if dot.is_some_and(|d| d.clicked()) {
                    actions.push(Action::ReadDot(id));
                } else if chevron.is_some_and(|c| c.clicked()) {
                    actions.push(Action::Fold(id));
                } else if response.double_clicked() {
                    actions.push(Action::Activate(id));
                } else if response.clicked() {
                    let held = ui.input(|i| i.modifiers);
                    actions.push(Action::Pick {
                        id,
                        toggle: held.command,
                        range: held.shift,
                    });
                }
            }
            if let Some(at) = list.reveal.filter(|at| *at < list.len) {
                let y = start + top_of(list, at);
                ui.scroll_to_rect(Rect::from_min_size(pos2(left, y), vec2(width, tall)), None);
            }
        });
    ui.data_mut(|d| d.insert_temp(placed(), seen));
    Scrolled {
        offset: area.state.clamped_offset().y,
        page: area.inner_rect.height(),
        total: area.content_size.y,
    }
}

/// Draws a row where `ui` is. Also answers the clicks on its dot and on its
/// conversation chevron, when it has them.
fn row(
    ui: &mut Ui,
    look: &Look,
    item: &Item,
    lines: u8,
) -> (Response, Option<Response>, Option<Response>) {
    let tall = height(lines);
    let (outer, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::click());
    response.widget_info(|| {
        let mut label = format!("{}, {}, {}", item.sender, item.subject, item.when);
        if item.unread {
            label = format!("{}, {label}", i18n("Unread"));
        }
        WidgetInfo::selected(Role::Button, true, item.chosen, label)
    });
    if !ui.is_rect_visible(outer) {
        return (response, None, None);
    }
    let mut rect = outer.shrink2(vec2(8.0, 0.0));
    if item.child {
        rect.min.x += 18.0;
    }
    let radius = CornerRadius::same(12);
    let painter = ui.painter();
    if item.chosen {
        painter.rect_filled(rect, radius, look.accent_soft);
    } else if let Some(tint) = item.tint {
        let wash = if response.hovered() { 0.28 } else { 0.16 };
        painter.rect_filled(rect, radius, tint.gamma_multiply(wash));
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
            Rect::from_min_size(pos2(rect.left(), rect.top() + 14.0), vec2(3.0, tall - 28.0)),
            CornerRadius::same(2),
            edge,
        );
    }

    let top = rect.top() + 18.0;
    let middle = rect.top() + 39.0;
    let bottom = rect.top() + 61.0;
    if item.unread {
        painter.circle_filled(pos2(rect.left() + 11.0, top), 4.0, look.accent);
    }
    let mut chevron_at = None;
    let circle = pos2(rect.left() + 38.0, rect.top() + 28.0);
    face(ui, look, circle, item);

    let x = match item.face {
        Face::Hidden => rect.left() + 24.0,
        _ => rect.left() + 64.0,
    };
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
    let importance = item.importance.map(|high| match high {
        true => ("warning", look.accent),
        false => ("arrow-down", look.faint),
    });
    let receipt = item.receipt.map(|read| {
        let ink = if read { RECEIVED } else { look.faint };
        ("check", ink)
    });
    for (name, ink) in [importance, receipt].into_iter().flatten() {
        icon(ui.painter(), pos2(end - 7.0, top), 13.0, name, ink);
        end -= 19.0;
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
        let at = x + width + 8.0;
        let count = text(
            ui,
            pos2(at, middle + 1.0),
            &item.count.to_string(),
            look.medium(11.5),
            look.faint,
            24.0,
        );
        if let Some(open) = item.folds {
            let chevron = if open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            icon(
                ui.painter(),
                pos2(at + count + 9.0, middle + 1.0),
                11.0,
                chevron,
                look.faint,
            );
            chevron_at = Some(Rect::from_min_max(
                pos2(at - 4.0, middle - 11.0),
                pos2(at + count + 17.0, middle + 13.0),
            ));
        }
    }
    let wide = rect.right() - 12.0 - x;
    match lines {
        0 => {}
        1 => {
            text(
                ui,
                pos2(x, bottom + 1.0),
                &item.preview,
                look.regular(12.5),
                look.quiet,
                wide,
            );
        }
        n => paragraph(
            ui,
            pos2(x, bottom - 7.0),
            &item.preview,
            look.regular(12.5),
            look.quiet,
            vec2(wide, f32::from(n) * LINE),
        ),
    }
    // Added after the row, so a click on either is its own.
    let within = |at: Rect, what: &str| {
        let id = ui.scope_id().with(what);
        ui.interact(at, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
    };
    let dot = item.markable.then(|| {
        let at = Rect::from_center_size(pos2(rect.left() + 11.0, top), vec2(16.0, 16.0));
        within(at, "dot")
    });
    let chevron = chevron_at.map(|at| within(at, "conversation"));
    (
        response.on_hover_cursor(CursorIcon::PointingHand),
        dot,
        chevron,
    )
}

/// The circle: initials, your own emoji, or the sender's picture.
pub(crate) fn face(ui: &Ui, look: &Look, at: Pos2, item: &Item) {
    const RADIUS: f32 = 16.0;
    match &item.face {
        Face::Initials => avatar(ui, look, at, RADIUS, &item.sender),
        Face::Named(name) => avatar(ui, look, at, RADIUS, name),
        Face::Emoji(emoji, fill) => {
            avatar_in(ui, look, at, RADIUS, "", *fill);
            ui.painter().text(
                at,
                Align2::CENTER_CENTER,
                emoji,
                look.regular(17.0),
                Color32::WHITE,
            );
        }
        Face::Picture(picture) => {
            let rect = Rect::from_center_size(at, vec2(2.0 * RADIUS, 2.0 * RADIUS));
            egui::Image::from_texture(picture)
                .corner_radius(CornerRadius::same(16))
                .paint_at(ui, rect);
        }
        Face::Hidden => {}
        Face::Group => {
            ui.painter().circle_filled(at, RADIUS, look.sunken);
            icon(ui.painter(), at, 16.0, "users", look.quiet);
        }
    }
}
