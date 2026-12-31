// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The Nodalia Design Language with Buzón's red, set in Nodalia Arco.
//!
//! Red means one thing here: something new, or the button that sends.

use std::sync::Arc;

use egui::epaint::text::{FontData, FontDefinitions};
use egui::{Color32, Context, FontFamily, FontId};
use nodalia_theme::for_egui::{self, color, Appearance};
use nodalia_theme::{Accent, Density, Mode, Palette};

/// The medium face: unread senders and the chosen row.
pub const MEDIUM: &str = "medium";
/// The semibold face: subjects, headings and initials.
pub const STRONG: &str = "strong";

/// The colours the views draw with.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub mode: Mode,
    pub palette: Palette,
    /// The desktop asks for less movement.
    pub still: bool,
    /// The window behind everything; the sidebar sits straight on it.
    pub window: Color32,
    /// The sheet the list and the reader are written on.
    pub paper: Color32,
    /// Fields and chips.
    pub sunken: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub quiet: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// The chosen row.
    pub accent_soft: Color32,
}

impl Look {
    pub fn new(dark: bool, still: bool) -> Self {
        let mode = if dark { Mode::Dark } else { Mode::Light };
        let palette = mode.palette_with(Accent::Buzon);
        let paper = color(palette.surface_panel);
        let ink = color(palette.text_primary);
        let quiet = color(palette.text_secondary);
        // Buzón's own red on light; on dark the theme's lighter one keeps contrast.
        let accent = if dark {
            color(palette.accent_default)
        } else {
            Color32::from_rgb(0xD4, 0x24, 0x1B)
        };
        Self {
            mode,
            still,
            window: color(palette.surface_window),
            paper,
            sunken: color(palette.surface_sunken),
            hover: paper.lerp_to_gamma(ink, if dark { 0.07 } else { 0.045 }),
            line: color(palette.border_subtle),
            ink,
            quiet,
            faint: paper.lerp_to_gamma(quiet, 0.68),
            accent,
            on_accent: color(palette.text_on_accent),
            accent_soft: paper.lerp_to_gamma(accent, if dark { 0.20 } else { 0.10 }),
            palette,
        }
    }

    pub fn dark(&self) -> bool {
        self.mode == Mode::Dark
    }

    /// Sets the style of `ctx`. Call again when the look changes.
    pub fn apply(&self, ctx: &Context) {
        for_egui::apply(
            ctx,
            &Appearance {
                mode: self.mode,
                accent: Accent::Buzon,
                density: Density::REGULAR,
                reduced_motion: self.still,
            },
        );
        ctx.all_styles_mut(|style| {
            let visuals = &mut style.visuals;
            visuals.selection.bg_fill = self.accent.gamma_multiply(0.3);
            visuals.selection.stroke.color = self.ink;
            visuals.text_cursor.stroke.color = self.accent;
            style.interaction.selectable_labels = false;
        });
    }

    pub fn regular(&self, size: f32) -> FontId {
        FontId::proportional(size)
    }

    pub fn medium(&self, size: f32) -> FontId {
        FontId::new(size, FontFamily::Name(MEDIUM.into()))
    }

    pub fn strong(&self, size: f32) -> FontId {
        FontId::new(size, FontFamily::Name(STRONG.into()))
    }
}

/// Nodalia Arco in the weights the views use, with egui's fonts behind it for
/// symbols. The host adds the system's fonts for the scripts neither has.
pub fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let [regular, medium, semibold, _] = nodalia_arco::UI;
    for (name, face, family) in [
        ("arco", regular, FontFamily::Proportional),
        (MEDIUM, medium, FontFamily::Name(MEDIUM.into())),
        (STRONG, semibold, FontFamily::Name(STRONG.into())),
    ] {
        let data = FontData::from_static(face);
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        let mut list = fallback.clone();
        list.insert(0, name.to_owned());
        fonts.families.insert(family, list);
    }
    nodalia_arco::scripts!(egui, fonts);
    nodalia_arco::install_emoji(&mut fonts);
    fonts
}
