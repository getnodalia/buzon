// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! A menu: context menus and the main one.

use egui::{pos2, vec2, CornerRadius, CursorIcon, Role, Sense, Stroke, Ui, WidgetInfo};

use crate::look::Look;
use crate::widgets::{icon, text, text_right};
use crate::Icon;

pub const WIDTH: f32 = 260.0;

pub enum Entry {
    Item {
        id: u64,
        name: String,
        icon: Option<Icon>,
        shortcut: String,
        /// It opens another menu.
        more: bool,
        /// It is ticked.
        on: bool,
        /// It destroys something.
        danger: bool,
        enabled: bool,
    },
    Separator,
}

impl Entry {
    pub fn item(id: u64, name: impl Into<String>, icon: Icon) -> Self {
        Self::Item {
            id,
            name: name.into(),
            icon: Some(icon),
            shortcut: String::new(),
            more: false,
            on: false,
            danger: false,
            enabled: true,
        }
    }
}

/// Draws the entries and returns the one picked.
pub fn show(ui: &mut Ui, look: &Look, entries: &[Entry]) -> Option<u64> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    for entry in entries {
        match entry {
            Entry::Separator => {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
                ui.painter().hline(
                    rect.left() + 8.0..=rect.right() - 8.0,
                    rect.center().y,
                    Stroke::new(1.0, look.line.lerp_to_gamma(look.ink, 0.08)),
                );
            }
            Entry::Item {
                id,
                name,
                icon: symbol,
                shortcut,
                more,
                on,
                danger,
                enabled,
            } => {
                let sense = if *enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 32.0), sense);
                response.widget_info(|| WidgetInfo::selected(Role::Button, *enabled, *on, name));
                if *enabled && (response.hovered() || response.has_focus()) {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(10), look.hover);
                }
                let ink = if !*enabled {
                    look.faint
                } else if *danger {
                    look.accent
                } else {
                    look.ink
                };
                let y = rect.center().y;
                if *on {
                    icon(
                        ui.painter(),
                        pos2(rect.left() + 18.0, y),
                        15.0,
                        "check",
                        look.accent,
                    );
                } else if let Some(symbol) = symbol {
                    let quiet = if *danger { look.accent } else { look.quiet };
                    icon(
                        ui.painter(),
                        pos2(rect.left() + 18.0, y),
                        15.0,
                        symbol,
                        quiet,
                    );
                }
                text(
                    ui,
                    pos2(rect.left() + 36.0, y),
                    name,
                    look.regular(13.5),
                    ink,
                    rect.width() - 100.0,
                );
                if *more {
                    icon(
                        ui.painter(),
                        pos2(rect.right() - 14.0, y),
                        12.0,
                        "chevron-right",
                        look.faint,
                    );
                } else if !shortcut.is_empty() {
                    text_right(
                        ui,
                        pos2(rect.right() - 10.0, y),
                        shortcut,
                        look.regular(12.0),
                        look.faint,
                    );
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() && *enabled {
                    picked = Some(*id);
                }
            }
        }
    }
    picked
}
