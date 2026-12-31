// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! What surrounds the message in the reading pane, drawn in Nodalia UI for
//! those who ask for it (`BUZON_NUI=1`): the warnings and the subject above
//! it, the reply bar below it and the pane with nothing open. The message
//! itself stays in the web view, and the find bar stays GTK's.

use std::cell::RefCell;
use std::rc::Rc;

use buzon_nui::reader::{self, Header, HeaderAction};
use egui::Color32;
use ndl::prelude::*;
use relm4::prelude::*;

use super::{MessageView, MessageViewInput, MessageViewOutput};
use crate::models::Message;
use crate::ui::message_row::RowAction;
use crate::ui::nui::{Surface, Themed};

/// What the frames draw.
#[derive(Default)]
struct State {
    header: Header,
    /// The icon, title and description of the pane with nothing open.
    empty: (&'static str, String, String),
    /// The message a reply would answer, and who it is from.
    answering: Option<(Message, String)>,
}

pub(super) struct NuiReader {
    state: Rc<RefCell<State>>,
    header: Rc<Surface>,
    empty: Rc<Surface>,
    answer: Rc<Surface>,
}

/// The GTK pieces of the pane the views take the place of.
pub(super) struct Replaces<'a> {
    pub(super) stack: &'a gtk::Stack,
    pub(super) empty: &'a gtk::Widget,
    pub(super) message: &'a gtk::Box,
    pub(super) header: &'a gtk::Box,
    pub(super) warning: &'a gtk::Revealer,
    pub(super) blocked: &'a gtk::Revealer,
}

impl NuiReader {
    pub(super) fn new(gtk: &Replaces<'_>, sender: &ComponentSender<MessageView>) -> Self {
        let state: Rc<RefCell<State>> = Default::default();

        let header = Self::header(&state, sender);
        header.area.set_vexpand(false);
        header.area.set_height_request(90);
        gtk.message
            .insert_child_after(&header.area, Some(gtk.header));
        for gone in [
            gtk.header.upcast_ref::<gtk::Widget>(),
            gtk.warning.upcast_ref(),
            gtk.blocked.upcast_ref(),
        ] {
            gone.set_visible(false);
        }

        let drawn = state.clone();
        let mut themed = Themed::default();
        let empty = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            let state = drawn.borrow();
            let (icon, title, why) = &state.empty;
            reader::empty_page(ui, look, icon, title, why);
        });
        gtk.stack.remove(gtk.empty);
        gtk.stack.add_named(&empty.area, Some("empty"));

        let drawn = state.clone();
        let out = sender.clone();
        let mut themed = Themed::default();
        let answer = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            let mut actions = Vec::new();
            let Some(name) = drawn.borrow().answering.as_ref().map(|a| a.1.clone()) else {
                return;
            };
            reader::answer(ui, look, ui.max_rect(), &name, &mut actions);
            for action in actions {
                let action = match action {
                    reader::Action::Reply => RowAction::Reply,
                    reader::Action::ReplyAll => RowAction::ReplyAll,
                    reader::Action::Forward => RowAction::Forward,
                    _ => continue,
                };
                if let Some((message, _)) = &drawn.borrow().answering {
                    let _ = out.output(MessageViewOutput::CardAction {
                        action,
                        message: Box::new(message.clone()),
                    });
                }
            }
        });
        answer.area.set_vexpand(false);
        answer.area.set_height_request(reader::ANSWER as i32);
        gtk.message.append(&answer.area);

        Self {
            state,
            header,
            empty,
            answer,
        }
    }

    fn header(state: &Rc<RefCell<State>>, sender: &ComponentSender<MessageView>) -> Rc<Surface> {
        let drawn = state.clone();
        let sender = sender.clone();
        let area: Rc<RefCell<Option<gtk::glib::WeakRef<gtk::GLArea>>>> = Default::default();
        let sized = area.clone();
        let mut themed = Themed::default();
        let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            let mut actions = Vec::new();
            let height =
                reader::header(ui, look, &drawn.borrow().header, &mut actions).ceil() as i32;
            let widget = sized.borrow().as_ref().and_then(|a| a.upgrade());
            if let Some(widget) = widget.filter(|w| w.height_request() != height) {
                // Not in the middle of drawing the frame that measured it.
                gtk::glib::idle_add_local_once(move || {
                    widget.set_height_request(height);
                    widget.queue_render();
                });
            }
            for action in actions {
                match action {
                    HeaderAction::LoadRemote => sender.input(MessageViewInput::LoadRemoteOnce),
                    HeaderAction::AllowSender => sender.input(MessageViewInput::AllowSenderAlways),
                    HeaderAction::ResetZoom => {
                        let _ = sender.output(MessageViewOutput::Zoom(0));
                    }
                    HeaderAction::Darken(on) => {
                        sender.input(MessageViewInput::SetMessageFlipped(on));
                    }
                    HeaderAction::ReaderView(on) => {
                        let _ = sender.output(MessageViewOutput::ReaderMode(on));
                    }
                }
            }
        });
        *area.borrow_mut() = Some(surface.area.downgrade());
        surface
    }

    /// Takes what the pane shows now.
    pub(super) fn sync(&self, view: &MessageView) {
        let header = header_of(view);
        let empty = (
            if view.checked.0 > 0 {
                "check"
            } else if view.drafts_view {
                "pencil"
            } else {
                "view-reading"
            },
            view.empty_title(),
            if view.checked.0 > 0 {
                crate::i18n::i18n("The actions above the list apply to all of them.")
            } else if view.drafts_view {
                crate::i18n::i18n("Choose a draft from the list to edit it here.")
            } else {
                crate::i18n::i18n("Choose a message from the list to read it here.")
            },
        );
        // A draft is written, not answered; and under a split reply one is
        // being written already.
        // The bar answers the latest of what others wrote, and names them.
        let answering = view
            .thread
            .iter()
            .filter(|m| !view.sent.contains(&(m.account_id, m.id)))
            .max_by_key(|m| m.timestamp)
            .or(view.current.as_ref())
            .filter(|_| view.current.is_some() && !view.drafts_view && !view.under_split)
            .map(|m| {
                let name = crate::models::shown_from_name(m).into_owned();
                (m.clone(), name)
            });
        self.answer.area.set_visible(answering.is_some());
        self.header
            .area
            .set_margin_top(if view.under_split { 14 } else { 0 });

        let mut state = self.state.borrow_mut();
        let changed = (
            state.header != header,
            state.empty != empty,
            state.answering.as_ref().map(|a| &a.1) != answering.as_ref().map(|a| &a.1),
        );
        state.header = header;
        state.empty = empty;
        state.answering = answering;
        drop(state);
        for (changed, surface) in [
            (changed.0, &self.header),
            (changed.1, &self.empty),
            (changed.2, &self.answer),
        ] {
            if changed {
                surface.redraw();
            }
        }
    }
}

fn header_of(view: &MessageView) -> Header {
    let Some(current) = view.current.as_ref() else {
        return Header::default();
    };
    let account = view
        .account_name
        .as_ref()
        .filter(|_| view.account_chip_shown)
        .map(|name| {
            let hex = view.account_color.as_deref().unwrap_or("#808080");
            let dark = ndl::StyleManager::default().is_dark();
            let (_, _, chrome) = view.theme_grounds(dark);
            let text = crate::color::tinted_text(hex, 0.18, &chrome, 4.5);
            let colour = |hex: &str| Color32::from_hex(hex).unwrap_or(Color32::GRAY);
            (
                name.clone(),
                colour(hex).gamma_multiply(0.18),
                colour(&text),
            )
        });
    // As the GTK header has them: a lone message shown full-bleed wears its
    // own tags here, and cards wear theirs in the page.
    let tags = if view.header_tags_shown() {
        crate::models::pills(&current.keywords, &current.labels, &view.tags)
            .into_iter()
            .map(|pill| match pill {
                crate::models::Pill::Tag(t) => (
                    t.name.clone(),
                    Color32::from_hex(&t.color).unwrap_or(Color32::GRAY),
                ),
                crate::models::Pill::Label(name) => {
                    let hue = crate::config::TAG_COLORS[crate::models::label_hue(&name)];
                    (name, Color32::from_hex(hue).unwrap_or(Color32::GRAY))
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    Header {
        warning: view
            .spoof_alert_shown()
            .then(|| view.sender_check.as_ref().map(|c| c.summary.clone()))
            .flatten(),
        blocked: (view.blocked && view.show_banner).then(|| current.from_addr.clone()),
        subject: view.shown_subject(current),
        account,
        tags,
        count: view.thread.len(),
        zoom: (view.zoom != view.zoom_default).then_some(view.zoom),
        darkened: view.theme_switch_shown.then(|| view.message_flipped()),
        reader_view: view.reader_switch_shown.then_some(view.reader_mode),
    }
}
