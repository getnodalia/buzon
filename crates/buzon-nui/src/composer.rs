// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Writing a message, on the same sheet it will be read on. The text itself is
//! the host's editor: the view reserves its place.

use buzon_i18n::i18n;
use egui::{pos2, vec2, CornerRadius, CursorIcon, Rect, Role, Sense, Stroke, Ui, WidgetInfo};

use crate::look::Look;
use crate::widgets::{avatar, icon, icon_button, line, pill, text, text_right};
use crate::Icon;

const TOOLBAR: f32 = 62.0;
const FIELD: f32 = 44.0;
/// Where the values of the fields start.
const VALUE: f32 = 100.0;

pub struct Person {
    pub name: String,
    pub address: String,
}

pub struct File {
    pub name: String,
    pub size: String,
    pub icon: Icon,
}

#[derive(Default)]
pub struct Model {
    pub from: String,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub subject: String,
    pub format: String,
    pub files: Vec<File>,
    pub signed: bool,
    pub encrypted: bool,
    pub important: bool,
    pub receipt: bool,
    /// "Draft saved at 09:41", or empty.
    pub saved: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Send,
    Schedule,
    OpenInWindow,
    SaveDraft,
    Discard,
    PickFrom,
    RemoveRecipient(String),
    ShowBcc,
    Format(Command),
    PickFormat,
    Attach,
    Cloud,
    RemoveFile(usize),
    Sign,
    Encrypt,
    Importance,
    Receipt,
    Contacts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Bold,
    Italic,
    Underline,
    Strike,
    List,
    Numbers,
    Quote,
    Link,
    Image,
    Signature,
    Translate,
    Assistant,
}

/// Draws the composer and returns where the editor goes.
pub fn show(
    ui: &mut Ui,
    look: &Look,
    model: &Model,
    controls: f32,
    actions: &mut Vec<Action>,
) -> Rect {
    let area = ui.max_rect();
    let y = area.top() + TOOLBAR / 2.0;
    let left = area.left() + 24.0;
    text(
        ui,
        pos2(left, y - 8.0),
        &i18n("New Message"),
        look.strong(17.0),
        look.ink,
        260.0,
    );
    text(
        ui,
        pos2(left, y + 12.0),
        &model.saved,
        look.regular(12.0),
        look.quiet,
        260.0,
    );
    let mut x = area.right() - controls - 30.0;
    for (name, label, action) in [
        ("delete", i18n("Discard"), Action::Discard),
        ("save", i18n("Save Draft"), Action::SaveDraft),
        (
            "external-link",
            i18n("Open in window"),
            Action::OpenInWindow,
        ),
    ] {
        if icon_button(ui, look, pos2(x, y), name, &label, false).clicked() {
            actions.push(action);
        }
        x -= 36.0;
    }

    // The envelope: who, to whom, about what.
    let mut top = area.top() + TOOLBAR;
    let rule = |ui: &Ui, y: f32| {
        ui.painter()
            .hline(left..=area.right() - 24.0, y, Stroke::new(1.0, look.line));
    };
    let label = |ui: &Ui, y: f32, value: &str| {
        text(
            ui,
            pos2(left, y),
            value,
            look.regular(13.0),
            look.quiet,
            VALUE - 32.0,
        );
    };

    rule(ui, top);
    let mid = top + FIELD / 2.0;
    label(ui, mid, &i18n("From"));
    let width = text(
        ui,
        pos2(area.left() + VALUE, mid),
        &model.from,
        look.regular(13.5),
        look.ink,
        area.width() - VALUE - 60.0,
    );
    icon(
        ui.painter(),
        pos2(area.left() + VALUE + width + 12.0, mid),
        12.0,
        "chevron-down",
        look.faint,
    );
    let from = Rect::from_min_size(pos2(area.left() + VALUE, top), vec2(width + 24.0, FIELD));
    if ui
        .interact(from, ui.scope_id().with("from"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::PickFrom);
    }
    top += FIELD;

    for (title, people) in [(i18n("To"), &model.to), (i18n("Cc"), &model.cc)] {
        rule(ui, top);
        let mid = top + FIELD / 2.0;
        label(ui, mid, &title);
        let mut x = area.left() + VALUE;
        for person in people {
            x += chip(ui, look, pos2(x, mid), person, actions) + 6.0;
        }
        top += FIELD;
    }
    let bcc = i18n("Bcc");
    let at = pos2(area.right() - 24.0, top - FIELD / 2.0);
    let w = text_right(ui, at, &bcc, look.medium(12.5), look.quiet);
    if ui
        .interact(
            Rect::from_min_size(pos2(at.x - w, at.y - 12.0), vec2(w, 24.0)),
            ui.scope_id().with("bcc"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::ShowBcc);
    }

    rule(ui, top);
    let mid = top + FIELD / 2.0;
    label(ui, mid, &i18n("Subject"));
    text(
        ui,
        pos2(area.left() + VALUE, mid),
        &model.subject,
        look.strong(15.0),
        look.ink,
        area.width() - VALUE - 30.0,
    );
    top += FIELD;
    rule(ui, top);

    // Formatting.
    let y = top + 26.0;
    let galley = line(ui, &model.format, look.medium(12.5), look.ink, 160.0);
    let picker = Rect::from_min_size(pos2(left, y - 15.0), vec2(galley.size().x + 40.0, 30.0));
    ui.painter()
        .rect_filled(picker, CornerRadius::same(15), look.sunken);
    ui.painter().galley(
        pos2(picker.left() + 13.0, y - galley.size().y / 2.0),
        galley,
        look.ink,
    );
    icon(
        ui.painter(),
        pos2(picker.right() - 15.0, y),
        11.0,
        "chevron-down",
        look.quiet,
    );
    let response = ui.interact(picker, ui.scope_id().with("format"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &model.format));
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        actions.push(Action::PickFormat);
    }
    let mut x = picker.right() + 28.0;
    let commands: [&[(Icon, String, Command)]; 3] = [
        &[
            ("bold", i18n("Bold"), Command::Bold),
            ("italic", i18n("Italic"), Command::Italic),
            ("underline", i18n("Underline"), Command::Underline),
            ("strikethrough", i18n("Strikethrough"), Command::Strike),
        ],
        &[
            ("list", i18n("Bulleted List"), Command::List),
            ("list-numbers", i18n("Numbered List"), Command::Numbers),
            ("quote", i18n("Quote"), Command::Quote),
            ("link", i18n("Insert Link"), Command::Link),
            ("image", i18n("Insert Image"), Command::Image),
        ],
        &[
            ("signature", i18n("Insert Signature"), Command::Signature),
            ("globe", i18n("Translate"), Command::Translate),
            ("sparkle", i18n("Assistant"), Command::Assistant),
        ],
    ];
    for group in commands {
        for (name, label, command) in group {
            if icon_button(ui, look, pos2(x, y), name, label, false).clicked() {
                actions.push(Action::Format(*command));
            }
            x += 34.0;
        }
        x += 12.0;
    }
    top += 52.0;

    // Sending, at the bottom where the writing ends.
    let footer = 70.0;
    let files = if model.files.is_empty() { 0.0 } else { 52.0 };
    let editor = Rect::from_min_max(
        pos2(left, top + 6.0),
        pos2(area.right() - 24.0, area.bottom() - footer - files),
    );
    let mut x = left;
    let y = editor.bottom() + files / 2.0;
    for (i, file) in model.files.iter().enumerate() {
        let name = line(ui, &file.name, look.medium(12.5), look.ink, 200.0);
        let size = line(ui, &file.size, look.regular(11.5), look.quiet, 80.0);
        let width = name.size().x + size.size().x + 80.0;
        let rect = Rect::from_min_size(pos2(x, y - 18.0), vec2(width, 36.0));
        ui.painter()
            .rect_filled(rect, CornerRadius::same(18), look.sunken);
        icon(ui.painter(), pos2(x + 20.0, y), 16.0, file.icon, look.quiet);
        let after = text(
            ui,
            pos2(x + 34.0, y),
            &file.name,
            look.medium(12.5),
            look.ink,
            200.0,
        );
        text(
            ui,
            pos2(x + 42.0 + after, y),
            &file.size,
            look.regular(11.5),
            look.quiet,
            80.0,
        );
        let close = pos2(rect.right() - 17.0, y);
        icon(ui.painter(), close, 12.0, "close", look.quiet);
        let response = ui.interact(
            Rect::from_center_size(close, vec2(24.0, 24.0)),
            ui.scope_id().with(("remove", i)),
            Sense::click(),
        );
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, i18n("Remove")));
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            actions.push(Action::RemoveFile(i));
        }
        x += width + 8.0;
    }

    let bar = Rect::from_min_max(pos2(area.left(), area.bottom() - footer), area.max);
    let writing = Footer {
        cloud: Some(true),
        pgp: true,
        signed: model.signed,
        encrypted: model.encrypted,
        marks: Some((model.important, model.receipt)),
        ..Footer::default()
    };
    crate::composer::footer(ui, look, bar, &writing, actions);
    editor
}

/// What the bar under the message offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Footer {
    /// Cloud attachments are set up, and whether one can be started now.
    pub cloud: Option<bool>,
    /// OpenPGP is there to sign and encrypt with.
    pub pgp: bool,
    pub signed: bool,
    pub encrypted: bool,
    /// The address book can be opened from here.
    pub contacts: bool,
    /// Importance and read receipt, for a host that has no menu for them.
    pub marks: Option<(bool, bool)>,
    /// Send queues the message for later.
    pub scheduled: bool,
    /// Too narrow for more than attaching and sending.
    pub narrow: bool,
}

/// Draws the bar and returns where the "send later" button is.
pub fn footer(
    ui: &mut Ui,
    look: &Look,
    bar: Rect,
    model: &Footer,
    actions: &mut Vec<Action>,
) -> Rect {
    let y = bar.center().y;
    ui.painter().hline(
        bar.left() + 24.0..=bar.right() - 24.0,
        bar.top() + 0.5,
        Stroke::new(1.0, look.line),
    );
    let mut x = bar.left() + 36.0;
    let mut button = |ui: &mut Ui,
                      name: Icon,
                      label: String,
                      action: Action,
                      on: bool,
                      actions: &mut Vec<Action>| {
        if icon_button(ui, look, pos2(x, y), name, &label, on).clicked() {
            actions.push(action);
        }
        x += 36.0;
    };
    button(
        ui,
        "attach",
        i18n("Attach files"),
        Action::Attach,
        false,
        actions,
    );
    if !model.narrow {
        if let Some(ready) = model.cloud {
            ui.add_enabled_ui(ready, |ui| {
                button(
                    ui,
                    "cloud",
                    i18n("Upload to cloud storage and share a link"),
                    Action::Cloud,
                    false,
                    actions,
                );
            });
        }
        if model.contacts {
            button(
                ui,
                "users",
                i18n("Open Contacts"),
                Action::Contacts,
                false,
                actions,
            );
        }
        if model.pgp {
            button(
                ui,
                "signature",
                i18n("Sign with your OpenPGP key"),
                Action::Sign,
                model.signed,
                actions,
            );
            button(
                ui,
                "lock",
                i18n("Encrypt with OpenPGP to every recipient's key"),
                Action::Encrypt,
                model.encrypted,
                actions,
            );
        }
        if let Some((important, receipt)) = model.marks {
            button(
                ui,
                "flag",
                i18n("Importance"),
                Action::Importance,
                important,
                actions,
            );
            button(
                ui,
                "check-square",
                i18n("Request a read receipt"),
                Action::Receipt,
                receipt,
                actions,
            );
        }
    }
    let later = pos2(bar.right() - 41.0, y);
    ui.painter().circle_filled(later, 19.0, look.sunken);
    if icon_button(ui, look, later, "clock", &i18n("Send options"), false).clicked() {
        actions.push(Action::Schedule);
    }
    let send = Rect::from_min_size(pos2(later.x - 166.0, y - 20.0), vec2(138.0, 40.0));
    let words = if model.scheduled {
        i18n("Schedule")
    } else {
        i18n("Send")
    };
    if pill(ui, look, send, Some("send"), &words, true).clicked() {
        actions.push(Action::Send);
    }
    Rect::from_center_size(later, vec2(38.0, 38.0))
}

/// A recipient. Returns the width it took.
fn chip(
    ui: &mut Ui,
    look: &Look,
    left_middle: egui::Pos2,
    person: &Person,
    actions: &mut Vec<Action>,
) -> f32 {
    let galley = line(ui, &person.name, look.medium(12.5), look.ink, 220.0);
    let width = galley.size().x + 58.0;
    let rect = Rect::from_min_size(pos2(left_middle.x, left_middle.y - 14.0), vec2(width, 28.0));
    ui.painter()
        .rect_filled(rect, CornerRadius::same(14), look.sunken);
    avatar(
        ui,
        look,
        pos2(rect.left() + 14.0, left_middle.y),
        10.0,
        &person.name,
    );
    ui.painter().galley(
        pos2(rect.left() + 30.0, left_middle.y - galley.size().y / 2.0),
        galley,
        look.ink,
    );
    let close = pos2(rect.right() - 14.0, left_middle.y);
    icon(ui.painter(), close, 11.0, "close", look.quiet);
    let response = ui.interact(
        rect,
        ui.scope_id().with(("chip", &person.address)),
        Sense::click(),
    );
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            true,
            format!("{} <{}>", person.name, person.address),
        )
    });
    if response
        .on_hover_text(&person.address)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::RemoveRecipient(person.address.clone()));
    }
    width
}
