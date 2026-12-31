// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Where the mail lives, asked in Nodalia UI before an account's form, for
//! those who ask for it (`BUZON_NUI=1`).
//!
//! It only chooses a provider: the form itself stays GTK, as its password
//! entries clear what was typed from memory.

use std::rc::Rc;

use buzon_nui::welcome::{self, Action, Step};
use ndl::prelude::*;
use relm4::ComponentSender;

use super::providers::Provider;
use super::{AccountsInput, AccountsWindow, AccountsWindowWidgets, PROVIDERS};
use crate::i18n::i18n;
use crate::ui::nui::{upload, Surface, Themed};

/// An area listing `providers`, which calls `pick` with the one chosen.
/// `heading` is whether it names itself or what surrounds it already does.
pub(crate) fn provider_picker(
    providers: Vec<&'static Provider>,
    heading: bool,
    pick: impl Fn(u32) + 'static,
) -> Rc<Surface> {
    let mut themed = Themed::default();
    let surface = Surface::new(buzon_nui::look::fonts(), move |ui| {
        let look = themed.of(ui);
        let listed = providers
            .iter()
            .enumerate()
            .map(|(at, p)| welcome::Provider {
                id: at as u64,
                name: i18n(p.label),
                detail: if p.hint.is_empty() {
                    String::new()
                } else {
                    i18n(p.hint)
                },
                icon: drawing_for(p.brand),
                mark: crate::desktop::brand::texture(p.brand, 40)
                    .and_then(|texture| upload(ui.ctx(), p.brand, &texture)),
            })
            .collect();
        let mut model = welcome::Model {
            step: Step::Providers {
                providers: listed,
                heading,
                import: false,
            },
        };
        for action in welcome::show(ui, look, &mut model).actions {
            if let Action::Pick(at) = action {
                if let Ok(at) = u32::try_from(at) {
                    pick(at);
                }
            }
        }
    });
    surface.area.set_vexpand(true);
    // The area keeps the surface alive as long as it is in the window.
    let held = Rc::clone(&surface);
    surface.area.connect_destroy(move |_| {
        let _ = &held;
    });
    surface
}

/// The editor's form, with the list of providers in front of it for a new
/// account. The returned stack shows one or the other.
pub(super) fn add_editor_picker(
    widgets: &AccountsWindowWidgets,
    sender: &ComponentSender<AccountsWindow>,
) -> Option<gtk::Stack> {
    let view = widgets
        .editor_page
        .child()
        .and_downcast::<ndl::ToolbarView>()?;
    let s = sender.clone();
    let picker = provider_picker(PROVIDERS.iter().collect(), true, move |at| {
        s.input_sender().emit(AccountsInput::PickProvider(at));
    });
    let stack = gtk::Stack::new();
    view.set_content(None::<&gtk::Widget>);
    stack.add_named(&widgets.form.page, Some("form"));
    stack.add_named(&picker.area, Some("providers"));
    view.set_content(Some(&stack));
    Some(stack)
}

impl AccountsWindow {
    /// Shows the provider list, or the form. There is nothing to save yet
    /// while the list is up.
    pub(super) fn show_picker(&self, widgets: &AccountsWindowWidgets, shown: bool) {
        let Some(stack) = &self.nui_picker else {
            return;
        };
        stack.set_visible_child_name(if shown { "providers" } else { "form" });
        widgets.save_btn.set_visible(!shown);
    }

    pub(super) fn on_pick_provider(
        &mut self,
        at: u32,
        widgets: &AccountsWindowWidgets,
        sender: ComponentSender<Self>,
    ) {
        widgets.form.provider_row.set_selected(at);
        self.show_picker(widgets, false);
        // Queued behind the form's own change of provider.
        sender.input_sender().emit(AccountsInput::ProviderPicked);
    }
}

/// Nodalia's drawing for a service that has no mark of its own.
fn drawing_for(brand: &str) -> &'static str {
    match brand {
        "mail-oauth" => "lock",
        "mail-jmap" => "network",
        _ => "mail",
    }
}

#[cfg(test)]
mod tests {
    use super::drawing_for;
    use crate::ui::accounts::PROVIDERS;

    #[test]
    fn every_provider_has_a_drawing() {
        for p in PROVIDERS {
            assert!(buzon_nui::has_icon(drawing_for(p.brand)), "{}", p.label);
        }
    }
}
