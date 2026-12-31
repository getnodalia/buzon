// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Nodalia UI inside the GTK window.

mod surface;

use buzon_nui::look::Look;

pub(crate) use surface::Surface;

/// Whether the person asked for the new interface.
pub(crate) fn wanted() -> bool {
    std::env::var_os("BUZON_NUI").is_some_and(|v| v == "1")
}

/// The look a surface draws with, made anew when the desktop's changes.
#[derive(Default)]
pub(crate) struct Themed(Option<Look>);

impl Themed {
    pub(crate) fn of(&mut self, ui: &egui::Ui) -> &Look {
        let dark = ndl::StyleManager::default().is_dark();
        let still = gtk::Settings::default().is_some_and(|s| !s.is_gtk_enable_animations());
        // A context made anew has none of the style.
        if ui.ctx().cumulative_pass_nr() == 0
            || self
                .0
                .as_ref()
                .is_some_and(|l| l.dark() != dark || l.still != still)
        {
            self.0 = None;
        }
        self.0.get_or_insert_with(|| {
            let look = Look::new(dark, still);
            look.apply(ui.ctx());
            ui.ctx().request_repaint();
            look
        })
    }
}
