// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The list of categories drawn in Nodalia UI, for those who ask for it
//! (`BUZON_NUI=1`).
//!
//! It picks rows in the GTK list, unseen, so asking before an open editor is
//! left, the search and the narrow window work as they do there. The pages
//! themselves stay GTK.

use std::rc::Rc;

use buzon_nui::preferences::{page_list, Nav};
use ndl::prelude::*;

use super::navigation::SIDE_PAGES;
use crate::i18n::i18n;
use crate::ui::nui::{Surface, Themed};

/// Puts the drawn list where `list` is, inside `scroller`.
pub(super) fn add_side_list(scroller: &gtk::ScrolledWindow, list: &gtk::ListBox) {
    let listed = list.clone();
    let mut themed = Themed::default();
    let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
        let look = themed.of(ui);
        draw(ui, look, &listed);
    });
    surface.area.set_vexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scroller.set_child(None::<&gtk::Widget>);
    column.append(list);
    column.append(&surface.area);
    list.set_visible(false);
    scroller.set_vscrollbar_policy(gtk::PolicyType::Never);
    scroller.set_child(Some(&column));

    // The area keeps the surface alive as long as it is in the window.
    let held = Rc::clone(&surface);
    surface.area.connect_destroy(move |_| {
        let _ = &held;
    });
    let redraw = Rc::downgrade(&surface);
    list.connect_selected_rows_changed(move |_| {
        if let Some(s) = redraw.upgrade() {
            s.redraw();
        }
    });
}

/// The row of `list` for the page `id`.
fn row_of(list: &gtk::ListBox, id: &str) -> Option<gtk::ListBoxRow> {
    let name = format!("page:{id}");
    let mut at = 0;
    while let Some(row) = list.row_at_index(at) {
        if row.widget_name() == name {
            return Some(row);
        }
        at += 1;
    }
    None
}

fn draw(ui: &mut egui::Ui, look: &buzon_nui::look::Look, list: &gtk::ListBox) {
    let pages: Vec<_> = SIDE_PAGES.iter().flat_map(|(_, pages)| *pages).collect();
    let chosen = list.selected_row().map(|row| row.widget_name());
    let current = pages
        .iter()
        .position(|p| chosen.as_deref() == Some(&format!("page:{}", p.id)));

    let headings: Vec<String> = SIDE_PAGES.iter().map(|(h, _)| i18n(h)).collect();
    let names: Vec<String> = pages.iter().map(|p| i18n(p.title)).collect();
    let mut entries = Vec::new();
    let mut at = 0;
    for ((_, section), heading) in SIDE_PAGES.iter().zip(&headings) {
        entries.push(Nav::Heading(heading));
        for page in *section {
            if row_of(list, page.id).is_some_and(|row| row.get_visible()) {
                entries.push(Nav::Page {
                    id: at as u64,
                    name: &names[at],
                    icon: drawing_for(page.id),
                });
            }
            at += 1;
        }
    }
    let current = current.map_or(u64::MAX, |at| at as u64);
    let picked = ui
        .scope_builder(
            egui::UiBuilder::new().max_rect(ui.max_rect().shrink2(egui::vec2(10.0, 0.0))),
            |ui| page_list(ui, look, &entries, current),
        )
        .inner;
    if let Some(row) = picked
        .and_then(|at| usize::try_from(at).ok())
        .and_then(|at| pages.get(at))
        .and_then(|page| row_of(list, page.id))
    {
        list.select_row(Some(&row));
        ui.ctx().request_repaint();
    }
}

/// Nodalia's drawing for a category.
fn drawing_for(id: &str) -> &'static str {
    match id {
        "accounts" => "user",
        "tags" => "tag",
        "filters" => "filter",
        "smart" => "search",
        "senders" => "users",
        "openpgp" => "lock",
        "cloud" => "cloud",
        "translation" => "translate",
        "contacts" => "book",
        "appearance" => "appearance",
        "focus" => "focus",
        "sidebar" => "sidebar",
        "list" => "list",
        "conversations" => "comment",
        "reading" => "mail",
        "composing" => "pencil",
        "privacy" => "shield",
        "assistants" => "network",
        "datetime" => "calendar",
        "system" => "layers",
        "backup" => "save",
        _ => "settings",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_has_a_drawing() {
        for page in SIDE_PAGES.iter().flat_map(|(_, pages)| *pages) {
            assert!(buzon_nui::has_icon(drawing_for(page.id)), "{}", page.id);
        }
    }
}
