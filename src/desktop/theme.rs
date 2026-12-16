//! Appearance themes: whole palettes the app can wear, on top of the
//! light/dark preference.
//!
//! Buzón normally paints itself in the system's own colors — stock
//! libadwaita plus the desktop accent — and that is still the default
//! ([`SYSTEM_ID`]). A theme replaces those colors wholesale: each one
//! carries a light and a dark palette, so "Follow system", "Light" and
//! "Dark" keep working exactly as before and simply pick which of the two
//! is on screen.
//!
//! The palettes themselves are T3 Code's theme library (MIT), converted to
//! sRGB by `tools/gen-themes.py` into [`crate::desktop::theme_palettes`]. This module
//! maps their product roles (canvas, surface, sidebar…) onto Nodalia
//! (`--ndl-*`) CSS variables — and the GTK named colors nodalia-gtk still
//! derives for a few chrome pieces — and keeps a single CSS provider up to
//! date with the active palette.
//!
//! Everything downstream follows from those tokens: the static stylesheet
//! uses `var(--ndl-*)`, and the reader, the composer and the
//! scheme-dependent CSS all read them back off the live theme
//! (`message_view::theme_grounds_for`), so a theme reaches message content
//! too.

use std::cell::RefCell;

use crate::desktop::theme_palettes::THEMES;

/// The stock look: no palette of our own, just Nodalia's with Buzón's
/// accent. The default, and what "no theme" saves as.
pub(crate) const SYSTEM_ID: &str = "system";

/// Buzón's accent, and the text drawn on it.
pub(crate) const ACCENT: &str = "#D4241B";
const ON_ACCENT: &str = "#ffffff";

/// One palette — a theme's colors for a single appearance (light or dark).
///
/// The roles are T3 Code's own; [`css`] is where they become libadwaita
/// colors. Fields are kept in the generator's order, and the whole palette
/// is carried even where nothing reads a role yet: it is a faithful copy of
/// the upstream theme, and the next surface that needs a color should find
/// it here rather than invent one.
#[allow(dead_code)]
pub(crate) struct Palette {
    pub(crate) canvas: &'static str,
    pub(crate) chrome: &'static str,
    pub(crate) toolbar: &'static str,
    pub(crate) toolbar_foreground: &'static str,
    pub(crate) toolbar_border: &'static str,
    pub(crate) toolbar_control: &'static str,
    pub(crate) toolbar_control_foreground: &'static str,
    pub(crate) toolbar_control_hover: &'static str,
    pub(crate) surface: &'static str,
    pub(crate) surface_raised: &'static str,
    pub(crate) surface_overlay: &'static str,
    pub(crate) text: &'static str,
    pub(crate) text_muted: &'static str,
    pub(crate) border: &'static str,
    pub(crate) input: &'static str,
    pub(crate) focus: &'static str,
    pub(crate) accent: &'static str,
    pub(crate) accent_foreground: &'static str,
    pub(crate) secondary: &'static str,
    pub(crate) secondary_foreground: &'static str,
    pub(crate) muted: &'static str,
    pub(crate) muted_foreground: &'static str,
    pub(crate) placeholder: &'static str,
    pub(crate) error: &'static str,
    pub(crate) error_foreground: &'static str,
    pub(crate) error_surface: &'static str,
    pub(crate) warning: &'static str,
    pub(crate) warning_foreground: &'static str,
    pub(crate) warning_surface: &'static str,
    pub(crate) accent_surface: &'static str,
    pub(crate) accent_surface_foreground: &'static str,
    pub(crate) message_surface: &'static str,
    pub(crate) code_background: &'static str,
    pub(crate) code_foreground: &'static str,
    pub(crate) sidebar: &'static str,
    pub(crate) sidebar_foreground: &'static str,
    pub(crate) sidebar_muted_foreground: &'static str,
    pub(crate) sidebar_control_surface: &'static str,
    pub(crate) sidebar_row_hover: &'static str,
    pub(crate) sidebar_row_active: &'static str,
    pub(crate) sidebar_row_selected: &'static str,
    pub(crate) sidebar_border: &'static str,
}

/// A theme: a name and its two palettes.
pub(crate) struct Theme {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) light: Palette,
    pub(crate) dark: Palette,
}

impl Theme {
    /// The palette for the appearance the app is in.
    pub(crate) fn variant(&self, dark: bool) -> &Palette {
        if dark {
            &self.dark
        } else {
            &self.light
        }
    }
}

/// Every bundled theme, in picker order. The stock look is not in here: it
/// is the absence of a theme, and the picker lists it first itself.
pub(crate) fn catalog() -> &'static [Theme] {
    THEMES
}

/// The theme with this id, or `None` for the stock look (and for an id from
/// a newer version's catalogue, which falls back to it).
fn find(id: &str) -> Option<&'static Theme> {
    if id.is_empty() || id == SYSTEM_ID {
        return None;
    }
    THEMES.iter().find(|t| t.id == id)
}

thread_local! {
    /// The provider carrying the active palette. Empty for the stock look.
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    /// The active theme's id, as saved.
    static CURRENT: RefCell<String> = const { RefCell::new(String::new()) };
    /// Who wants telling when the theme changes — the reader and the
    /// composer, which bake colors into their documents. A watcher that
    /// returns `false` (its widget is gone) is dropped.
    static WATCHERS: RefCell<Vec<Box<dyn Fn() -> bool>>> = const { RefCell::new(Vec::new()) };
}

/// Install the theme provider and paint `id`'s palette.
///
/// Call once, early in app startup and *before* anything else listens for
/// the color scheme: the palette has to be in place by the time the
/// scheme-dependent CSS and the reader read the theme's colors back on a
/// light/dark flip, and GTK runs `notify::dark` handlers in the order they
/// were connected.
pub(crate) fn install(id: &str) {
    ndl::StyleManager::default().set_accent(Some((ACCENT, ON_ACCENT)));
    let provider = gtk::CssProvider::new();
    if let Some(display) = gtk::gdk::Display::default() {
        // Above the static stylesheet and the scheme-dependent provider, so
        // a theme's colors win wherever they are defined, and above the
        // user's gtk.css, whose named colors from a theming tool would
        // otherwise hide the theme picked here (#593). Under the stock look
        // this provider is empty, so that file still colors the app.
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
    PROVIDER.with(|p| *p.borrow_mut() = Some(provider));
    CURRENT.with(|c| *c.borrow_mut() = id.to_string());
    repaint();
    // A light/dark flip swaps which of the theme's two palettes is on.
    ndl::StyleManager::default().connect_dark_notify(|_| repaint());
}

/// Switch to `id` (or [`SYSTEM_ID`] for the stock look) and tell everything
/// that has colors baked into it.
pub(crate) fn set(id: &str) {
    let changed = CURRENT.with(|c| {
        if *c.borrow() == id {
            return false;
        }
        *c.borrow_mut() = id.to_string();
        true
    });
    if !changed {
        return;
    }
    repaint();
    WATCHERS.with(|w| w.borrow_mut().retain(|watch| watch()));
}

/// The active theme's id (`""` before `install`, [`SYSTEM_ID`] for stock).
fn current() -> String {
    CURRENT.with(|c| c.borrow().clone())
}

/// The palette on screen for `dark`, or `None` under the stock look.
fn palette(dark: bool) -> Option<&'static Palette> {
    find(&current()).map(|t| t.variant(dark))
}

/// Run `f` whenever the theme changes; it is dropped once it returns
/// `false`, which is how a widget that has since been destroyed drops out.
/// A light/dark flip does *not* call these — listeners for that already
/// have libadwaita's own `notify::dark`.
pub(crate) fn connect_changed(f: impl Fn() -> bool + 'static) {
    WATCHERS.with(|w| w.borrow_mut().push(Box::new(f)));
}

/// Load the active palette (or nothing at all) into the provider.
fn repaint() {
    let dark = ndl::StyleManager::default().is_dark();
    let css = palette(dark).map(|p| css(p, dark)).unwrap_or_default();
    PROVIDER.with(|p| {
        if let Some(provider) = p.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

/// A palette as Nodalia `--ndl-*` variables (what Buzón's stylesheet and
/// nodalia-gtk widgets read), plus GTK named-color aliases for chrome that
/// still resolves through those names, and the one rule that needs writing
/// out.
///
/// The gap between the message list and the reading pane is the
/// exception: a GtkPaned separator takes no token, so it is cleared here by
/// class. The list and the reader are islands a gap apart, so the separator
/// between them must show the window ground and no hairline: the border and
/// shadow resets are load-bearing, since the toolkit draws the hairline as a
/// shadow. Because this string is empty under the stock look, none of it
/// reaches an unthemed window — stock Nodalia tokens stay in charge.
///
/// Nodalia's status tokens are a pair for text: `-fg` is the color a message,
/// a star or a file-type glyph is drawn in on an ordinary surface, and `-bg`
/// the pale tint behind it. They take the palette's own `*_foreground` and
/// `*_surface`. The solid fill and the text on it, which a destructive button
/// wears, are the GTK named colors (`error_bg_color` and `error_fg_color`).
/// Feeding the solid pair to the tokens left every error line and star in a
/// light theme white, or black in a dark one.
///
/// The sidebar's divider keeps the toolkit's own shade values rather than
/// the palette's `sidebar_border`: every theme's tint is lighter than the
/// sidebar behind it, which drew a bright line down the window beside the
/// rail. Black at the stock opacity reads as a shadow, the way the system
/// look does.
fn css(p: &Palette, dark: bool) -> String {
    let (sidebar_border, shade) = if dark {
        ("rgba(0, 0, 0, 0.36)", "rgba(0, 0, 0, 0.25)")
    } else {
        ("rgba(0, 0, 0, 0.07)", "rgba(0, 0, 0, 0.07)")
    };
    let on_error = crate::color::readable_text(p.error);
    let on_warning = crate::color::readable_text(p.warning);
    format!(
        "\
:root {{\
--ndl-color-surface-window: {chrome};\
--ndl-color-surface-panel: {sidebar};\
--ndl-color-surface-sunken: {surface};\
--ndl-color-surface-raised: {raised};\
--ndl-color-text-primary: {text};\
--ndl-color-text-secondary: {muted};\
--ndl-color-text-on-accent: {accent_fg};\
--ndl-color-accent-default: {accent};\
--ndl-color-accent-text: {accent};\
--ndl-color-accent-hover: {accent};\
--ndl-color-accent-pressed: {accent};\
--ndl-color-border-subtle: {border};\
--ndl-color-border-strong: {border};\
--ndl-color-selection-bg: {accent};\
--ndl-color-status-danger-bg: {error_surface};\
--ndl-color-status-danger-fg: {error_text};\
--ndl-color-status-warning-bg: {warning_surface};\
--ndl-color-status-warning-fg: {warning_text};\
--ndl-color-control-bg: {surface};\
--ndl-color-control-bg-hover: {raised};\
}}\
@define-color window_bg_color {chrome};\
@define-color window_fg_color {text};\
@define-color view_bg_color {surface};\
@define-color view_fg_color {text};\
@define-color headerbar_bg_color {toolbar};\
@define-color headerbar_fg_color {toolbar_fg};\
@define-color headerbar_backdrop_color {chrome};\
@define-color headerbar_border_color {toolbar_fg};\
@define-color headerbar_shade_color {border};\
@define-color headerbar_darker_shade_color {border};\
@define-color sidebar_bg_color {sidebar};\
@define-color sidebar_fg_color {sidebar_fg};\
@define-color sidebar_backdrop_color {sidebar};\
@define-color sidebar_border_color {sidebar_border};\
@define-color sidebar_shade_color {shade};\
@define-color secondary_sidebar_bg_color {surface};\
@define-color secondary_sidebar_fg_color {text};\
@define-color secondary_sidebar_backdrop_color {surface};\
@define-color secondary_sidebar_border_color {border};\
@define-color secondary_sidebar_shade_color {border};\
@define-color card_bg_color {raised};\
@define-color card_fg_color {text};\
@define-color card_shade_color {border};\
@define-color dialog_bg_color {overlay};\
@define-color dialog_fg_color {text};\
@define-color popover_bg_color {overlay};\
@define-color popover_fg_color {text};\
@define-color popover_shade_color {border};\
@define-color thumbnail_bg_color {raised};\
@define-color thumbnail_fg_color {text};\
@define-color accent_bg_color {accent};\
@define-color accent_fg_color {accent_fg};\
@define-color destructive_bg_color {error};\
@define-color destructive_fg_color {on_error};\
@define-color destructive_color {error_text};\
@define-color error_bg_color {error};\
@define-color error_fg_color {on_error};\
@define-color error_color {error_text};\
@define-color warning_bg_color {warning};\
@define-color warning_fg_color {on_warning};\
@define-color warning_color {warning_text};\
@define-color shade_color {shade};\
@define-color scrollbar_outline_color {surface};\
.mail-split > separator {{background-color: transparent;\
border: none;box-shadow: none;outline: none;}}",
        chrome = p.chrome,
        text = p.text,
        surface = p.surface,
        toolbar = p.toolbar,
        toolbar_fg = p.toolbar_foreground,
        border = p.border,
        sidebar = p.sidebar,
        sidebar_fg = p.sidebar_foreground,
        raised = p.surface_raised,
        overlay = p.surface_overlay,
        accent = p.accent,
        accent_fg = p.accent_foreground,
        muted = p.text_muted,
        error = p.error,
        error_text = p.error_foreground,
        error_surface = p.error_surface,
        warning = p.warning,
        warning_text = p.warning_foreground,
        warning_surface = p.warning_surface,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Status text is read on the theme's own surfaces: every theme, light
    /// and dark, has to keep it apart from them. 3:1 is WCAG's floor for
    /// glyphs and large text, which the star and the file-type icons are.
    #[test]
    fn status_text_reads_on_every_theme_surface() {
        for theme in catalog() {
            for dark in [false, true] {
                let p = theme.variant(dark);
                for (role, text) in [
                    ("error", p.error_foreground),
                    ("warning", p.warning_foreground),
                ] {
                    for (ground_name, ground) in [
                        ("surface", p.surface),
                        ("raised", p.surface_raised),
                        ("chrome", p.chrome),
                    ] {
                        let ratio = crate::color::contrast_of(text, ground);
                        assert!(
                            ratio.is_some_and(|r| r >= 3.0),
                            "{} ({}): {role} text {text} on {ground_name} {ground} is {ratio:?}",
                            theme.id,
                            if dark { "dark" } else { "light" },
                        );
                    }
                }
            }
        }
    }

    /// The tokens the stylesheet colors text with carry the text colors, not
    /// the text-on-a-solid-fill ones.
    #[test]
    fn status_tokens_carry_the_text_colors() {
        for theme in catalog() {
            for dark in [false, true] {
                let p = theme.variant(dark);
                let sheet = css(p, dark);
                for (token, value) in [
                    ("--ndl-color-status-danger-fg", p.error_foreground),
                    ("--ndl-color-status-danger-bg", p.error_surface),
                    ("--ndl-color-status-warning-fg", p.warning_foreground),
                    ("--ndl-color-status-warning-bg", p.warning_surface),
                ] {
                    assert!(
                        sheet.contains(&format!("{token}: {value};")),
                        "{}: {token} is not {value}",
                        theme.id
                    );
                }
            }
        }
    }
}
