// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Buzón's translations: which language the interface speaks, the gettext
//! lookups in it, and the direction it is written in.
//!
//! Strings use named placeholders, `i18n_f("Sent by {name}", &[("name", who)])`,
//! so a translator can move them around. `tools/update-pot.sh` finds them by
//! these function names, so renaming one means changing it there too.

use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use gettextrs::LocaleCategory;

/// The gettext domain: catalogues are `<dir>/<language>/LC_MESSAGES/buzon.mo`.
const DOMAIN: &str = "buzon";

/// Keeps the `LANGUAGE` the session started with, so "follow the system" can
/// return to it in a restarted Buzón that inherited the chosen one.
const SESSION_LANGUAGE: &str = "BUZON_LANGUAGE_ORIG";

/// The variables that name the language, strongest first.
const VARIABLES: [&str; 4] = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"];

/// The languages written from right to left.
const RIGHT_TO_LEFT: [&str; 12] = [
    "ar", "ckb", "dv", "fa", "he", "iw", "ps", "sd", "syr", "ug", "ur", "yi",
];

/// Whether the windows ended up right to left, as the toolkit reported.
static RTL: AtomicBool = AtomicBool::new(false);

/// Sets up translations. Call it before the first string is shown and before
/// the toolkit starts, while nothing else is reading the environment.
/// `chosen` is the language picked in Settings, empty to follow the system.
pub fn init(chosen: &str) {
    apply_language(chosen);
    if !adopt_locale() {
        // The session names a locale this system does not have. Without a
        // fallback the program stays in the "C" locale, which is not UTF-8.
        env::set_var("LC_ALL", "C.UTF-8");
        adopt_locale();
    }
    // A failure here leaves the interface in English, which is all there is to
    // do about it this early.
    if let Some(dir) = catalogue_dir() {
        let _ = gettextrs::bindtextdomain(DOMAIN, dir);
    }
    let _ = gettextrs::bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = gettextrs::textdomain(DOMAIN);
}

/// Switches the program to the locale the environment names, if it exists.
fn adopt_locale() -> bool {
    // SAFETY: setlocale is unsafe while another thread may be using the locale.
    // Only `init` calls this, before the program has started any thread.
    unsafe { gettextrs::setlocale(LocaleCategory::LcAll, "") }.is_some()
}

/// Makes `code` the interface language for lookups from now on and for any
/// program Buzón starts; empty returns to the session's own. A string already
/// looked up may keep its old translation until Buzón restarts.
pub fn apply_language(code: &str) {
    let session = env::var_os(SESSION_LANGUAGE);
    if session.is_none() {
        let now = env::var_os("LANGUAGE").unwrap_or_default();
        env::set_var(SESSION_LANGUAGE, now);
    }
    // The code comes from a settings file, and the environment cannot hold a NUL.
    if !code.is_empty() && !code.contains('\0') {
        env::set_var("LANGUAGE", code);
    } else if let Some(session) = session {
        // The first time there is nothing to restore: LANGUAGE is still the
        // session's own.
        if session.is_empty() {
            env::remove_var("LANGUAGE");
        } else {
            env::set_var("LANGUAGE", session);
        }
    }
}

/// The values of the variables that name the language, strongest first,
/// skipping the unset ones. `LANGUAGE` lists translations only, so it is left
/// out when the question is about the locale itself.
pub fn locale_env(with_language: bool) -> impl Iterator<Item = String> {
    VARIABLES
        .into_iter()
        .skip(usize::from(!with_language))
        .filter_map(|name| env::var(name).ok())
}

/// The interface language as the environment names it (`es`, `pt_BR`,
/// `de_DE.UTF-8`), or empty when nothing does.
pub fn language_code() -> String {
    first_code(locale_env(true))
}

fn first_code(mut values: impl Iterator<Item = String>) -> String {
    let value = values.find(|v| !v.is_empty()).unwrap_or_default();
    value.split(':').next().unwrap_or_default().to_owned()
}

/// Whether the interface language is written from right to left. `chosen` is
/// the language picked in Settings, empty to follow the system.
pub fn ui_is_rtl(chosen: &str) -> bool {
    if chosen.is_empty() {
        locale_env(true)
            .find(|v| !v.trim().is_empty())
            .is_some_and(|v| is_rtl_locale(&v))
    } else {
        is_rtl_locale(chosen)
    }
}

/// Reads a locale name or a `LANGUAGE` list, of which the first entry counts.
fn is_rtl_locale(value: &str) -> bool {
    let first = value.split(':').map(str::trim).find(|s| !s.is_empty());
    let language = first
        .and_then(|name| name.split(['_', '.', '@', '-']).next())
        .unwrap_or_default();
    RIGHT_TO_LEFT
        .iter()
        .any(|known| language.eq_ignore_ascii_case(known))
}

/// Records the direction the windows are drawn in.
pub fn set_rtl(rtl: bool) {
    RTL.store(rtl, Ordering::Relaxed);
}

/// Whether the windows are drawn right to left, for content Buzón lays out
/// itself. False until [`set_rtl`] has been called.
pub fn is_rtl() -> bool {
    RTL.load(Ordering::Relaxed)
}

/// Where the catalogues are: `BUZON_LOCALEDIR`, then the source tree's build,
/// then beside the installed program, then the system's. The first directory
/// that holds a Buzón catalogue wins.
fn catalogue_dir() -> Option<PathBuf> {
    let overridden = env::var_os("BUZON_LOCALEDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let source_tree = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(|root| root.join("po/.build"));
    // <prefix>/bin/buzon keeps its catalogues in <prefix>/share/locale.
    let installed = env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("share/locale")));
    let system = ["/usr/local/share/locale", "/usr/share/locale"].map(PathBuf::from);
    overridden
        .into_iter()
        .chain(source_tree)
        .chain(installed)
        .chain(system)
        .find(|dir| has_catalogue(dir))
}

fn has_catalogue(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|languages| {
        languages.flatten().any(|language| {
            let messages = language.path().join("LC_MESSAGES");
            messages.join(format!("{DOMAIN}.mo")).is_file()
        })
    })
}

/// gettext answers an empty string with the catalogue's own header, and cannot
/// take a NUL: neither is a string to translate.
fn translatable(text: &str) -> bool {
    !text.is_empty() && !text.contains('\0')
}

/// The translation of `text`, or `text` itself.
pub fn i18n(text: &str) -> String {
    if translatable(text) {
        gettextrs::gettext(text)
    } else {
        text.to_owned()
    }
}

/// The translation in the plural form the language uses for `n`.
pub fn ni18n(singular: &str, plural: &str, n: u32) -> String {
    if translatable(singular) && translatable(plural) {
        gettextrs::ngettext(singular, plural, n)
    } else if n == 1 {
        singular.to_owned()
    } else {
        plural.to_owned()
    }
}

/// [`i18n`], then each `{name}` filled in from `args`.
pub fn i18n_f(text: &str, args: &[(&str, &str)]) -> String {
    fill(i18n(text), args)
}

/// [`ni18n`], then each `{name}` filled in from `args`.
pub fn ni18n_f(singular: &str, plural: &str, n: u32, args: &[(&str, &str)]) -> String {
    fill(ni18n(singular, plural, n), args)
}

/// Marks a string for translation where no lookup can run yet, such as in a
/// constant. Pass it to [`i18n`] when it is shown.
pub const fn i18n_noop(text: &'static str) -> &'static str {
    text
}

/// Replaces each `{name}` with its value, one argument after another, leaving
/// placeholders nobody named.
pub fn fill(text: String, args: &[(&str, &str)]) -> String {
    args.iter().fold(text, |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_filled_in_the_order_of_the_arguments() {
        let fill = |text: &str, args: &[(&str, &str)]| fill(text.to_owned(), args);
        assert_eq!(fill("{n} of {n}", &[("n", "3")]), "3 of 3");
        assert_eq!(fill("{a} {b}", &[("a", "{b}"), ("b", "x")]), "x x");
        assert_eq!(fill("{a} {b}", &[("a", "x"), ("b", "{a}")]), "x {a}");
        assert_eq!(fill("{who} {", &[("n", "3")]), "{who} {");
    }

    #[test]
    fn right_to_left_locales() {
        for name in [
            "fa_IR.UTF-8",
            "fa",
            "ar",
            "AR",
            "ar_EG.UTF-8",
            "ar-EG",
            "he:en",
            " :ar",
            "ur_PK",
            "ckb_IQ",
            "sd@devanagari",
        ] {
            assert!(is_rtl_locale(name), "{name:?}");
        }
        for name in [
            "en_US", "C", "C.UTF-8", "POSIX", "", ":", "en:fa", "fr: ar", "fr_FR", "fil_PH", "ha",
            "arx", "@ar",
        ] {
            assert!(!is_rtl_locale(name), "{name:?}");
        }
    }

    #[test]
    fn a_chosen_language_sets_the_direction() {
        assert!(ui_is_rtl("ar_EG"));
        assert!(!ui_is_rtl("es"));
    }

    #[test]
    fn the_language_is_the_first_entry_of_the_first_value_set() {
        let code = |values: &[&str]| {
            first_code(
                values
                    .iter()
                    .map(|v| v.to_string())
                    .collect::<Vec<_>>()
                    .into_iter(),
            )
        };
        assert_eq!(code(&["de:en", "it_IT.UTF-8"]), "de");
        assert_eq!(code(&["", "", "fr"]), "fr");
        assert_eq!(code(&["es_ES.UTF-8"]), "es_ES.UTF-8");
        assert_eq!(code(&[":", "fr"]), "");
        assert_eq!(code(&[]), "");
    }

    #[test]
    fn empty_and_nul_strings_are_not_looked_up() {
        assert_eq!(i18n(""), "");
        assert_eq!(i18n("a\0b"), "a\0b");
        assert_eq!(ni18n("", "many", 1), "");
        assert_eq!(ni18n("one\0", "many", 2), "many");
    }

    #[test]
    fn formatted_plurals_fill_the_selected_fallback_without_a_catalogue() {
        // A NUL in the unused form prevents lookup regardless of the host locale.
        assert_eq!(
            ni18n_f("{n} item", "{n} items\0", 1, &[("n", "1")]),
            "1 item"
        );
        assert_eq!(
            ni18n_f("{n} item\0", "{n} items", 0, &[("n", "0")]),
            "0 items"
        );
    }

    #[test]
    fn a_catalogue_directory_must_hold_a_buzon_catalogue() {
        let dir = env::temp_dir().join(format!("buzon-i18n-test-{}", std::process::id()));
        let messages = dir.join("es/LC_MESSAGES");
        std::fs::create_dir_all(&messages).unwrap();
        std::fs::write(messages.join("other.mo"), b"").unwrap();
        assert!(!has_catalogue(&dir));
        std::fs::write(messages.join("buzon.mo"), b"").unwrap();
        assert!(has_catalogue(&dir));
        assert!(!has_catalogue(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
