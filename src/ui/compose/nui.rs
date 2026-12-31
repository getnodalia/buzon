// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The bar under the message drawn in Nodalia UI, for those who ask for it
//! (`BUZON_NUI=1`): sending, attaching and signing.
//!
//! The fields and the editor stay GTK, so what is typed stays in GTK's hands.
//! Each button sends what the header's button did.

use std::cell::RefCell;
use std::rc::Rc;

use buzon_nui::composer::{self, Action, Footer};
use ndl::prelude::*;
use relm4::ComponentSender;

use super::messages::ComposeInput;
use super::{Compose, ComposeWidgets};
use crate::ui::nui::{Surface, Themed};

/// Height of the bar.
const HEIGHT: i32 = 68;

pub(super) struct NuiFooter {
    surface: Rc<Surface>,
    shot: Rc<RefCell<Footer>>,
}

/// The widgets a press goes through, so the buttons and the model agree.
struct Through {
    sign: gtk::ToggleButton,
    encrypt: gtk::ToggleButton,
    /// The send options, opened beside their button.
    menu: gtk::Popover,
    input: relm4::Sender<ComposeInput>,
}

impl Through {
    fn press(&self, action: Action, later: egui::Rect) {
        let message = match action {
            Action::Send => ComposeInput::Send,
            Action::Attach => ComposeInput::AttachFiles,
            Action::Cloud => ComposeInput::CloudAttach,
            Action::Contacts => ComposeInput::OpenContacts,
            Action::Sign => return self.sign.set_active(!self.sign.is_active()),
            Action::Encrypt => return self.encrypt.set_active(!self.encrypt.is_active()),
            Action::Schedule => {
                self.menu.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
                    later.left() as i32,
                    later.top() as i32,
                    later.width() as i32,
                    later.height() as i32,
                )));
                return self.menu.popup();
            }
            _ => return,
        };
        let _ = self.input.send(message);
    }
}

impl NuiFooter {
    pub(super) fn new(
        widgets: &ComposeWidgets,
        menu: gtk::Popover,
        sender: &ComponentSender<Compose>,
    ) -> Self {
        let through = Through {
            sign: widgets.sign_btn.clone(),
            encrypt: widgets.encrypt_btn.clone(),
            menu: menu.clone(),
            input: sender.input_sender().clone(),
        };
        let shot: Rc<RefCell<Footer>> = Default::default();
        let drawn = shot.clone();
        let mut themed = Themed::default();
        let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
            let look = themed.of(ui);
            let model = drawn.borrow().clone();
            let mut actions = Vec::new();
            let later = composer::footer(ui, look, ui.max_rect(), &model, &mut actions);
            for action in actions {
                through.press(action, later);
                ui.ctx().request_repaint();
            }
        });
        surface.area.set_vexpand(false);
        surface.area.set_size_request(-1, HEIGHT);
        widgets.toolbar_root.add_bottom_bar(&surface.area);

        menu.set_parent(&surface.area);
        menu.set_position(gtk::PositionType::Top);
        surface.area.connect_destroy(move |_| menu.unparent());

        // Escape is the composer's, wherever in it the keyboard is.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let input = sender.input_sender().clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gtk::gdk::Key::Escape {
                return gtk::glib::Propagation::Proceed;
            }
            let _ = input.send(ComposeInput::Cancel);
            gtk::glib::Propagation::Stop
        });
        surface.area.add_controller(keys);

        Self { surface, shot }
    }
}

impl Compose {
    /// Hands the bar what it shows.
    pub(super) fn refresh_nui(&self) {
        let Some(nui) = &self.nui else {
            return;
        };
        let footer = Footer {
            cloud: (!self.cloud_accounts.is_empty()).then_some(self.cloud_busy == 0),
            pgp: crate::mail::pgp::available(),
            signed: self.sign,
            encrypted: self.encrypt,
            contacts: true,
            marks: None,
            scheduled: self.send_at.is_some(),
            narrow: self.narrow,
        };
        if *nui.shot.borrow() != footer {
            *nui.shot.borrow_mut() = footer;
        }
        nui.surface.redraw();
    }
}
