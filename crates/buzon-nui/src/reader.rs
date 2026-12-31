// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The reader. A conversation is drawn as one thread: a line runs through the
//! people in it, older messages fold into a single line on it, and the ones
//! being read open onto the sheet.

use buzon_i18n::{i18n, ni18n_f};
use egui::{
    pos2, vec2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Role, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo,
};

use crate::look::Look;
use crate::widgets::{avatar, icon, icon_button, icon_button_as, line, tag, text, text_right};
use crate::Icon;

/// Where the thread line runs, from the reader's left edge.
const SPINE: f32 = 38.0;
/// Where the words start.
const TEXT: f32 = 68.0;
const TOOLBAR: f32 = 62.0;

pub struct Attachment {
    pub name: String,
    pub size: String,
    pub icon: Icon,
}

/// Something to know before reading a message, with what can be done about it:
/// blocked images, an invitation, a mailing list, a signature, a warning.
pub struct Banner {
    pub icon: Icon,
    pub text: String,
    /// The buttons, in order.
    pub choices: Vec<String>,
    /// It warns of a risk.
    pub warning: bool,
}

/// The body of an open message: the host puts its web view in this much room.
pub struct Body {
    pub height: f32,
}

pub enum Message {
    /// A message folded into one line.
    Folded {
        id: u64,
        sender: String,
        preview: String,
        when: String,
    },
    /// Several older ones folded together.
    Earlier { count: usize },
    Open {
        id: u64,
        sender: String,
        address: String,
        to: String,
        when: String,
        banners: Vec<Banner>,
        body: Body,
        attachments: Vec<Attachment>,
    },
}

#[derive(Default)]
pub struct Model {
    pub subject: String,
    pub account: String,
    pub tag: Option<(String, Color32)>,
    pub starred: bool,
    pub darken: bool,
    pub shield: bool,
    pub messages: Vec<Message>,
    /// Who a reply would go to.
    pub reply_to: String,
    /// What to say in place of a conversation, when none is open.
    pub empty: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Reply,
    ReplyAll,
    Forward,
    Star,
    Archive,
    Spam,
    Delete,
    Snooze,
    Tag,
    More,
    Darken,
    Shield,
    Expand(u64),
    ShowEarlier,
    MessageMenu(u64),
    ReplyTo(u64),
    Recipients(u64),
    Attachment(u64, usize),
    /// A button of a banner: message, banner, button.
    Banner(u64, usize, usize),
}

/// Where a web view goes, in the coordinates of the `Ui` the reader was drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub message: u64,
    pub rect: Rect,
    /// The part of it that is on screen.
    pub visible: Rect,
}

/// `controls` is the width the window buttons need at the right of the toolbar.
pub fn show(
    ui: &mut Ui,
    look: &Look,
    model: &Model,
    controls: f32,
    actions: &mut Vec<Action>,
) -> Vec<Slot> {
    let area = ui.max_rect();
    if let Some((title, why)) = &model.empty {
        crate::widgets::empty(ui, look, area, "view-reading", title, why);
        return Vec::new();
    }
    toolbar(ui, look, model, area, controls, actions);
    let mut slots = Vec::new();
    let body = Rect::from_min_max(
        pos2(area.left(), area.top() + TOOLBAR),
        pos2(area.right(), area.bottom() - ANSWER),
    );
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(body);
        ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            heading(ui, look, model, actions);
            thread(ui, look, model, body, &mut slots, actions);
        });
    });

    // Answering is where the conversation ends.
    let bar = Rect::from_min_max(pos2(area.left(), body.bottom()), area.max);
    answer(ui, look, bar, &model.reply_to, actions);
    slots
}

fn toolbar(
    ui: &mut Ui,
    look: &Look,
    model: &Model,
    area: Rect,
    controls: f32,
    actions: &mut Vec<Action>,
) {
    let y = area.top() + TOOLBAR / 2.0;
    let mut x = area.left() + 30.0;
    let groups: [&[(Icon, String, Action, bool)]; 3] = [
        &[
            ("reply", i18n("Reply"), Action::Reply, false),
            ("reply-all", i18n("Reply All"), Action::ReplyAll, false),
            ("forward", i18n("Forward"), Action::Forward, false),
        ],
        &[
            ("archive", i18n("Archive"), Action::Archive, false),
            ("delete", i18n("Delete"), Action::Delete, false),
            ("warning", i18n("Mark as Spam"), Action::Spam, false),
        ],
        &[
            ("star", i18n("Star"), Action::Star, model.starred),
            ("clock", i18n("Snooze"), Action::Snooze, false),
            ("tag", i18n("Tags"), Action::Tag, false),
            ("more-horizontal", i18n("More"), Action::More, false),
        ],
    ];
    for group in groups {
        for (name, label, action, on) in group {
            if icon_button(ui, look, pos2(x, y), name, label, *on).clicked() {
                actions.push(action.clone());
            }
            x += 36.0;
        }
        x += 16.0;
    }
    // The two switches of the message itself.
    let mut x = area.right() - controls - 30.0;
    for (name, label, action, on) in [
        (
            "shield",
            i18n("Privacy protection"),
            Action::Shield,
            model.shield,
        ),
        (
            "moon",
            i18n("Light / Dark Mode"),
            Action::Darken,
            model.darken,
        ),
    ] {
        if icon_button(ui, look, pos2(x, y), name, &label, on).clicked() {
            actions.push(action);
        }
        x -= 36.0;
    }
}

fn heading(ui: &mut Ui, look: &Look, model: &Model, _actions: &mut Vec<Action>) {
    let width = ui.available_width();
    let mut job = egui::epaint::text::LayoutJob::simple(
        model.subject.clone(),
        look.strong(22.0),
        look.ink,
        width - 56.0,
    );
    job.wrap.max_rows = 3;
    let galley = ui.painter().layout_job(job);
    let height = galley.size().y + 52.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let left = rect.left() + 24.0;
    ui.painter()
        .galley(pos2(left, rect.top() + 4.0), galley.clone(), look.ink);
    let y = rect.top() + galley.size().y + 22.0;
    let mut x = left;
    if let Some((name, dot)) = &model.tag {
        let w = line(ui, name, look.medium(11.5), look.quiet, 200.0)
            .size()
            .x
            + 26.0;
        tag(ui, look, pos2(x + w, y), name, *dot);
        x += w + 10.0;
    }
    let count = model.messages.iter().fold(0, |n, m| {
        n + match m {
            Message::Earlier { count } => *count,
            _ => 1,
        }
    });
    let count = ni18n_f(
        "{n} message",
        "{n} messages",
        count as u32,
        &[("n", &count.to_string())],
    );
    x += text(
        ui,
        pos2(x, y),
        &count,
        look.regular(12.5),
        look.quiet,
        160.0,
    ) + 14.0;
    text(
        ui,
        pos2(x, y),
        &model.account,
        look.regular(12.5),
        look.faint,
        rect.right() - x - 24.0,
    );
}

fn thread(
    ui: &mut Ui,
    look: &Look,
    model: &Model,
    clip: Rect,
    slots: &mut Vec<Slot>,
    actions: &mut Vec<Action>,
) {
    // The line goes in first, under the faces, once their places are known.
    let spine = ui.painter().add(egui::Shape::Noop);
    let mut first: Option<f32> = None;
    let mut last = 0.0;
    let mut x = 0.0;
    for message in &model.messages {
        let node = match message {
            Message::Earlier { count } => {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let label = ni18n_f(
                    "Show {n} earlier message",
                    "Show {n} earlier messages",
                    *count as u32,
                    &[("n", &count.to_string())],
                );
                response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                let at = pos2(rect.left() + SPINE, rect.center().y);
                for dy in [-5.0, 0.0, 5.0] {
                    ui.painter()
                        .circle_filled(at + vec2(0.0, dy), 1.8, look.faint);
                }
                let ink = if response.hovered() {
                    look.ink
                } else {
                    look.quiet
                };
                text(
                    ui,
                    pos2(rect.left() + TEXT, at.y),
                    &label,
                    look.medium(12.5),
                    ink,
                    rect.width() - TEXT - 24.0,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::ShowEarlier);
                }
                at
            }
            Message::Folded {
                id,
                sender,
                preview,
                when,
            } => {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
                response.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, format!("{sender}, {when}"))
                });
                if response.hovered() {
                    ui.painter().rect_filled(
                        rect.shrink2(vec2(10.0, 2.0)),
                        CornerRadius::same(12),
                        look.hover,
                    );
                }
                if response.has_focus() {
                    ui.painter().rect_stroke(
                        rect.shrink2(vec2(10.0, 2.0)),
                        CornerRadius::same(12),
                        Stroke::new(2.0, look.accent),
                        StrokeKind::Inside,
                    );
                }
                let at = pos2(rect.left() + SPINE, rect.center().y);
                avatar(ui, look, at, 11.0, sender);
                let end = rect.right() - 24.0;
                let w = text_right(ui, pos2(end, at.y), when, look.regular(12.0), look.quiet);
                let left = rect.left() + TEXT;
                let name = text(
                    ui,
                    pos2(left, at.y),
                    sender,
                    look.medium(13.0),
                    look.ink,
                    170.0,
                );
                let from = left + name + 12.0;
                text(
                    ui,
                    pos2(from, at.y),
                    preview,
                    look.regular(13.0),
                    look.quiet,
                    end - w - from - 16.0,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::Expand(*id));
                }
                at
            }
            Message::Open {
                id,
                sender,
                address,
                to,
                when,
                banners,
                body,
                attachments,
            } => {
                ui.add_space(8.0);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                let at = pos2(rect.left() + SPINE, rect.top() + 22.0);
                avatar(ui, look, at, 18.0, sender);
                let left = rect.left() + TEXT;
                let end = rect.right() - 24.0;
                let menu = ui.scope_id().with(("menu", *id));
                if icon_button_as(
                    ui,
                    look,
                    menu,
                    pos2(end - 12.0, at.y - 8.0),
                    "more-horizontal",
                    &i18n("More"),
                    false,
                )
                .clicked()
                {
                    actions.push(Action::MessageMenu(*id));
                }
                let answer = ui.scope_id().with(("reply", *id));
                if icon_button_as(
                    ui,
                    look,
                    answer,
                    pos2(end - 48.0, at.y - 8.0),
                    "reply",
                    &i18n("Reply"),
                    false,
                )
                .clicked()
                {
                    actions.push(Action::ReplyTo(*id));
                }
                let w = text_right(
                    ui,
                    pos2(end - 76.0, at.y - 8.0),
                    when,
                    look.regular(12.0),
                    look.quiet,
                );
                let limit = end - 90.0 - w - left;
                let name = text(
                    ui,
                    pos2(left, at.y - 8.0),
                    sender,
                    look.strong(14.0),
                    look.ink,
                    limit,
                );
                text(
                    ui,
                    pos2(left + name + 8.0, at.y - 8.0),
                    address,
                    look.regular(12.0),
                    look.faint,
                    limit - name - 8.0,
                );
                let shown = text(
                    ui,
                    pos2(left, at.y + 12.0),
                    to,
                    look.regular(12.0),
                    look.quiet,
                    end - left - 20.0,
                );
                icon(
                    ui.painter(),
                    pos2(left + shown + 10.0, at.y + 12.0),
                    11.0,
                    "chevron-down",
                    look.faint,
                );
                let recipients =
                    Rect::from_min_size(pos2(left, at.y + 3.0), vec2(shown + 18.0, 18.0));
                let response =
                    ui.interact(recipients, ui.scope_id().with(("to", *id)), Sense::click());
                response.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, i18n("Show recipients"))
                });
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    actions.push(Action::Recipients(*id));
                }

                ui.add_space(6.0);
                for (i, banner) in banners.iter().enumerate() {
                    banner_row(ui, look, *id, i, banner, actions);
                }
                let (slot, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), body.height), Sense::hover());
                let rect = Rect::from_min_max(
                    pos2(slot.left() + TEXT, slot.top()),
                    pos2(slot.right() - 24.0, slot.bottom()),
                );
                slots.push(Slot {
                    message: *id,
                    rect,
                    visible: rect.intersect(clip),
                });

                if !attachments.is_empty() {
                    attachment_row(ui, look, *id, attachments, actions);
                }
                ui.add_space(14.0);
                at
            }
        };
        x = node.x;
        first.get_or_insert(node.y);
        last = node.y;
    }
    if let Some(first) = first {
        ui.painter().set(
            spine,
            egui::Shape::line_segment(
                [pos2(x, first), pos2(x, last)],
                Stroke::new(2.0, look.line.lerp_to_gamma(look.ink, 0.07)),
            ),
        );
    }
    ui.add_space(10.0);
}

fn banner_row(
    ui: &mut Ui,
    look: &Look,
    id: u64,
    index: usize,
    banner: &Banner,
    actions: &mut Vec<Action>,
) {
    let width = ui.available_width() - TEXT - 24.0;
    if let Some(choice) = notice(ui, look, TEXT, width, (id, index), banner) {
        actions.push(Action::Banner(id, index, choice));
    }
}

/// A warning or an offer in its own rounded strip, `left` in from the edge.
/// Says which of its buttons was clicked.
fn notice(
    ui: &mut Ui,
    look: &Look,
    left: f32,
    width: f32,
    salt: (u64, usize),
    banner: &Banner,
) -> Option<usize> {
    // The buttons sit at the right; the words take what they leave.
    let buttons: Vec<f32> = banner
        .choices
        .iter()
        .map(|c| line(ui, c, look.medium(12.5), look.ink, 180.0).size().x + 28.0)
        .collect();
    let taken: f32 = buttons.iter().map(|w| w + 6.0).sum();
    let ink = if banner.warning {
        look.accent
    } else {
        look.ink
    };
    let words = ui.painter().layout(
        banner.text.clone(),
        look.regular(12.5),
        ink,
        (width - taken - 52.0).max(120.0),
    );
    let height = (words.size().y + 20.0).max(44.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let rect = Rect::from_min_size(pos2(row.left() + left, row.top()), vec2(width, height));
    let fill = if banner.warning {
        look.accent_soft
    } else {
        look.sunken
    };
    ui.painter().rect_filled(rect, CornerRadius::same(14), fill);
    let y = rect.center().y;
    icon(
        ui.painter(),
        pos2(rect.left() + 22.0, y),
        16.0,
        banner.icon,
        ink,
    );
    ui.painter().galley(
        pos2(rect.left() + 40.0, y - words.size().y / 2.0),
        words,
        ink,
    );
    let mut clicked = None;
    let mut x = rect.right() - 8.0 - taken + 6.0;
    for (i, (label, width)) in banner.choices.iter().zip(&buttons).enumerate() {
        let button = Rect::from_min_size(pos2(x, y - 14.0), vec2(*width, 28.0));
        let response = ui.interact(
            button,
            ui.scope_id().with(("banner", salt, i)),
            Sense::click(),
        );
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        let fill = if response.hovered() {
            look.paper.lerp_to_gamma(look.ink, 0.06)
        } else {
            look.paper
        };
        ui.painter()
            .rect_filled(button, CornerRadius::same(14), fill);
        text(
            ui,
            pos2(button.left() + 14.0, y),
            label,
            look.medium(12.5),
            look.ink,
            180.0,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
        x += width + 6.0;
    }
    ui.add_space(8.0);
    clicked
}

fn attachment_row(
    ui: &mut Ui,
    look: &Look,
    id: u64,
    attachments: &[Attachment],
    actions: &mut Vec<Action>,
) {
    ui.add_space(10.0);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let mut x = row.left() + TEXT;
    for (i, file) in attachments.iter().enumerate() {
        let name = line(ui, &file.name, look.medium(12.5), look.ink, 200.0)
            .size()
            .x;
        let size = line(ui, &file.size, look.regular(11.5), look.quiet, 80.0)
            .size()
            .x;
        let width = name.max(size) + 56.0;
        if x + width > row.right() - 24.0 {
            break;
        }
        let rect = Rect::from_min_size(pos2(x, row.top()), vec2(width, 44.0));
        let response = ui.interact(rect, ui.scope_id().with(("file", id, i)), Sense::click());
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("{}, {}", file.name, file.size))
        });
        let stroke = if response.hovered() || response.has_focus() {
            look.accent
        } else {
            look.line.lerp_to_gamma(look.ink, 0.08)
        };
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0, stroke),
            StrokeKind::Inside,
        );
        icon(
            ui.painter(),
            pos2(x + 24.0, rect.center().y),
            18.0,
            file.icon,
            look.quiet,
        );
        text(
            ui,
            pos2(x + 44.0, rect.center().y - 8.0),
            &file.name,
            look.medium(12.5),
            look.ink,
            200.0,
        );
        text(
            ui,
            pos2(x + 44.0, rect.center().y + 9.0),
            &file.size,
            look.regular(11.5),
            look.quiet,
            80.0,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::Attachment(id, i));
        }
        x += width + 8.0;
    }
}

/// How tall [`answer`] is drawn.
pub const ANSWER: f32 = 68.0;

/// The bar a conversation ends on: answer, answer everyone, or pass it on.
pub fn answer(ui: &mut Ui, look: &Look, bar: Rect, reply_to: &str, actions: &mut Vec<Action>) {
    // A little above the middle: what is under the bar may have a handle
    // standing on its top edge.
    let middle = bar.center().y - 4.0;
    ui.painter()
        .hline(bar.x_range(), bar.top(), Stroke::new(1.0, look.line));
    let field = Rect::from_min_max(
        pos2(bar.left() + TEXT - 46.0, middle - 20.0),
        pos2(bar.right() - 112.0, middle + 20.0),
    );
    let response = ui.interact(field, ui.scope_id().with("answer"), Sense::click());
    let label = buzon_i18n::i18n_f("Reply to {name}…", &[("name", reply_to)]);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let fill = if response.hovered() {
        look.sunken.lerp_to_gamma(look.ink, 0.05)
    } else {
        look.sunken
    };
    ui.painter()
        .rect_filled(field, CornerRadius::same(20), fill);
    text(
        ui,
        pos2(field.left() + 18.0, field.center().y),
        &label,
        look.regular(13.5),
        look.quiet,
        field.width() - 36.0,
    );
    if response.on_hover_cursor(CursorIcon::Text).clicked() {
        actions.push(Action::Reply);
    }
    for (i, (name, label, action)) in [
        ("reply-all", i18n("Reply All"), Action::ReplyAll),
        ("forward", i18n("Forward"), Action::Forward),
    ]
    .into_iter()
    .enumerate()
    {
        let at = pos2(field.right() + 30.0 + i as f32 * 38.0, middle);
        let id = ui.scope_id().with(("answer", name));
        if icon_button_as(ui, look, id, at, name, &label, false).clicked() {
            actions.push(action);
        }
    }
}

/// What stands above an open conversation: warnings, the subject and what it
/// is about, and the switches of the message itself.
#[derive(Default, Clone, PartialEq)]
pub struct Header {
    /// The sender could not be vouched for.
    pub warning: Option<String>,
    /// Remote content is held back; this says whose.
    pub blocked: Option<String>,
    pub subject: String,
    /// The account it came to, with its chip's fill and text.
    pub account: Option<(String, Color32, Color32)>,
    pub tags: Vec<(String, Color32)>,
    /// Messages in the conversation, shown from two up.
    pub count: usize,
    /// The zoom in percent, while it is away from the default.
    pub zoom: Option<u32>,
    /// The light and dark switch, and whether it is flipped.
    pub darkened: Option<bool>,
    /// The reader view switch, and whether it is on.
    pub reader_view: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderAction {
    LoadRemote,
    AllowSender,
    ResetZoom,
    Darken(bool),
    ReaderView(bool),
}

/// Draws `header` from the top of `ui` and says how tall it came out.
pub fn header(ui: &mut Ui, look: &Look, header: &Header, actions: &mut Vec<HeaderAction>) -> f32 {
    ui.spacing_mut().item_spacing.y = 0.0;
    let top = ui.cursor().top();
    let width = ui.available_width();
    let gap = |ui: &mut Ui, height: f32| {
        ui.allocate_exact_size(vec2(width, height), Sense::hover());
    };
    gap(ui, 8.0);
    if let Some(words) = &header.warning {
        let banner = Banner {
            icon: "warning",
            text: words.clone(),
            choices: Vec::new(),
            warning: true,
        };
        notice(ui, look, 16.0, width - 32.0, (0, 0), &banner);
        gap(ui, 8.0);
    }
    if let Some(from) = &header.blocked {
        let banner = Banner {
            icon: "shield",
            text: i18n("Remote content (images, trackers) is blocked to protect your privacy."),
            choices: vec![i18n("Load"), i18n("Always allow sender")],
            warning: false,
        };
        let top = ui.cursor().top();
        let clicked = notice(ui, look, 16.0, width - 32.0, (0, 1), &banner);
        // Who "always" means.
        let strip = Rect::from_min_max(pos2(ui.min_rect().left(), top), ui.min_rect().max);
        ui.interact(strip, ui.scope_id().with("blocked-from"), Sense::hover())
            .on_hover_text(from);
        match clicked {
            Some(0) => actions.push(HeaderAction::LoadRemote),
            Some(1) => actions.push(HeaderAction::AllowSender),
            _ => {}
        }
        gap(ui, 8.0);
    }
    let left = ui.min_rect().left() + 24.0;
    let row_top = ui.cursor().top();
    let right = switches(
        ui,
        look,
        header,
        pos2(ui.min_rect().left() + width - 30.0, row_top + 18.0),
        actions,
    );
    let room = Rect::from_min_max(
        pos2(left, row_top + 4.0),
        pos2((right - 8.0).max(left + 80.0), row_top + 4.0 + 400.0),
    );
    let mut child = ui.new_child(UiBuilder::new().id_salt("subject").max_rect(room));
    let subject = child.add(
        egui::Label::new(
            egui::RichText::new(&header.subject)
                .font(look.strong(21.0))
                .color(look.ink),
        )
        .wrap()
        .selectable(true),
    );
    gap(ui, subject.rect.height().max(28.0) + 8.0);

    let about = header.account.is_some() || !header.tags.is_empty() || header.count > 1;
    if about {
        let (row, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
        let y = row.center().y;
        let mut x = left;
        if let Some((name, fill, ink)) = &header.account {
            let words = line(ui, name, look.strong(11.5), *ink, 220.0);
            let size = words.size();
            let chip = Rect::from_min_size(pos2(x, y - 10.0), vec2(size.x + 18.0, 20.0));
            ui.painter().rect_filled(chip, CornerRadius::same(8), *fill);
            ui.painter()
                .galley(pos2(x + 9.0, y - size.y / 2.0), words, *ink);
            x = chip.right() + 8.0;
        }
        for (name, dot) in &header.tags {
            let w = line(ui, name, look.medium(11.5), look.quiet, 200.0)
                .size()
                .x
                + 26.0;
            if x + w > row.right() - 24.0 {
                break;
            }
            tag(ui, look, pos2(x + w, y), name, *dot);
            x += w + 8.0;
        }
        if header.count > 1 {
            let count = header.count.to_string();
            let words = ni18n_f(
                "{n} message",
                "{n} messages",
                header.count as u32,
                &[("n", &count)],
            );
            text(
                ui,
                pos2(x, y),
                &words,
                look.regular(12.5),
                look.quiet,
                160.0,
            );
        }
    }
    gap(ui, 8.0);
    ui.cursor().top() - top
}

/// The message's own switches, laid from `at` leftwards. Says where they end.
fn switches(
    ui: &mut Ui,
    look: &Look,
    header: &Header,
    at: Pos2,
    actions: &mut Vec<HeaderAction>,
) -> f32 {
    let mut x = at.x;
    if let Some(on) = header.reader_view {
        if icon_button(
            ui,
            look,
            pos2(x, at.y),
            "view-reading",
            &i18n("Reader View"),
            on,
        )
        .clicked()
        {
            actions.push(HeaderAction::ReaderView(!on));
        }
        x -= 36.0;
    }
    if let Some(on) = header.darkened {
        if icon_button(
            ui,
            look,
            pos2(x, at.y),
            "moon",
            &i18n("Light / Dark Mode"),
            on,
        )
        .clicked()
        {
            actions.push(HeaderAction::Darken(!on));
        }
        x -= 36.0;
    }
    if let Some(zoom) = header.zoom {
        let words = line(ui, &format!("{zoom}%"), look.medium(12.0), look.ink, 80.0);
        let size = words.size();
        let chip = Rect::from_min_size(
            pos2(x + 18.0 - size.x - 18.0, at.y - 12.0),
            vec2(size.x + 18.0, 24.0),
        );
        let response = ui.interact(chip, ui.scope_id().with("zoom"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{zoom}%")));
        ui.painter()
            .rect_filled(chip, CornerRadius::same(12), look.sunken);
        ui.painter().galley(
            pos2(chip.left() + 9.0, at.y - size.y / 2.0),
            words,
            look.ink,
        );
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(HeaderAction::ResetZoom);
        }
        x = chip.left() - 18.0;
    }
    x + 18.0
}

/// The pane with nothing open in it.
pub fn empty_page(ui: &mut Ui, look: &Look, icon: Icon, title: &str, why: &str) {
    crate::widgets::empty(ui, look, ui.max_rect(), icon, title, why);
}
