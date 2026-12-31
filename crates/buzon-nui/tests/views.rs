// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The views, driven the way a person drives them: by what is on screen.

use std::cell::RefCell;
use std::rc::Rc;

use buzon_nui::{form, list, look, reader};
use egui::{vec2, Role, Ui};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

/// Runs `draw` with Buzón's look, once its fonts are in.
fn harness<'a>(mut draw: impl FnMut(&mut Ui, &look::Look) + 'a) -> Harness<'a> {
    let look = look::Look::new(false, true);
    let mut ready = false;
    let mut harness = Harness::builder()
        .with_size(vec2(800.0, 600.0))
        .build_ui(move |ui| {
            if !ready {
                ui.ctx().set_fonts(look::fonts());
                look.apply(ui.ctx());
                ready = true;
                ui.ctx().request_repaint();
                return;
            }
            draw(ui, &look);
        });
    harness.run();
    harness
}

#[test]
fn clicking_a_message_in_the_list_opens_it() {
    let mut model = list::Model {
        title: "Inbox".into(),
        days: vec![list::Day {
            name: "Today".into(),
            items: vec![list::Item {
                id: 7,
                sender: "Sophie Turner".into(),
                subject: "Roadmap".into(),
                when: "07:53".into(),
                ..Default::default()
            }],
        }],
        ..Default::default()
    };
    let actions = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&actions);
    let mut screen = harness(move |ui, look| {
        list::show(ui, look, &mut model, &mut seen.borrow_mut());
    });
    screen
        .get_by_role_and_label(Role::Button, "Sophie Turner, Roadmap, 07:53")
        .click();
    screen.run();
    assert_eq!(*actions.borrow(), [list::Action::Open(7)]);
}

#[test]
fn the_toolbar_of_a_conversation_reports_what_was_pressed() {
    let model = reader::Model {
        subject: "Roadmap".into(),
        ..Default::default()
    };
    let actions = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&actions);
    let mut screen = harness(move |ui, look| {
        reader::show(ui, look, &model, 0.0, &mut seen.borrow_mut());
    });
    screen.get_by_label("Archive").click();
    screen.run();
    assert_eq!(*actions.borrow(), [reader::Action::Archive]);
}

#[test]
fn an_empty_reader_offers_nothing_to_press() {
    let model = reader::Model {
        empty: Some(("No message selected".into(), "Choose one.".into())),
        ..Default::default()
    };
    let screen = harness(move |ui, look| {
        reader::show(ui, look, &model, 0.0, &mut Vec::new());
    });
    assert!(screen.query_by_label("Archive").is_none());
}

#[test]
fn a_switch_flips_and_says_so() {
    let mut sections = vec![form::Section {
        title: String::new(),
        hint: String::new(),
        rows: vec![form::Row::new(
            3,
            "Desktop notifications",
            form::Control::Switch(false),
        )],
    }];
    let actions = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&actions);
    let mut screen = harness(move |ui, look| {
        let mut outcome = form::Outcome::default();
        form::show(ui, look, &mut sections, &mut outcome);
        seen.borrow_mut().extend(outcome.actions);
    });
    screen.get_by_label("Desktop notifications").click();
    screen.run();
    assert_eq!(*actions.borrow(), [form::Action::Toggle(3, true)]);
}
