// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Reply attribution template normalization and placeholder expansion.

/// Built-in English reply attribution template.
pub const DEFAULT_TEMPLATE: &str = "On {date} at {time}, {name} wrote:";

/// Normalize a user-entered template for persistence, returning empty when it
/// matches the default or contains only whitespace.
pub fn stored_template(text: &str, default_template: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == default_template {
        String::new()
    } else {
        trimmed.to_owned()
    }
}

/// Expand `{name}`, `{address}`, `{date}`, and `{time}` placeholders in `template`,
/// falling back to `default_template` when blank and to `address` when `name` is blank.
pub fn format(
    template: &str,
    default_template: &str,
    name: &str,
    address: &str,
    date: &str,
    time: &str,
) -> String {
    let trimmed = template.trim();
    let active = if trimmed.is_empty() {
        default_template
    } else {
        trimmed
    };
    let display_name = if name.trim().is_empty() {
        address
    } else {
        name
    };

    active
        .replace("{name}", display_name)
        .replace("{address}", address)
        .replace("{date}", date)
        .replace("{time}", time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_template_used_when_blank_and_name_falls_back_to_address() {
        let out = format(
            "   ",
            DEFAULT_TEMPLATE,
            " ",
            "ada@example.org",
            "2026-01-02",
            "14:30",
        );
        assert_eq!(out, "On 2026-01-02 at 14:30, ada@example.org wrote:");
    }

    #[test]
    fn custom_template_trims_and_preserves_unknown_placeholders() {
        let out = format(
            "  {name} <{address}>, {date} {time} {other}: ",
            DEFAULT_TEMPLATE,
            "Ada",
            "ada@example.org",
            "May 1",
            "09:00",
        );
        assert_eq!(out, "Ada <ada@example.org>, May 1 09:00 {other}:");
    }

    #[test]
    fn stored_template_clears_default_and_whitespace() {
        assert_eq!(stored_template("   ", DEFAULT_TEMPLATE), "");
        assert_eq!(stored_template(DEFAULT_TEMPLATE, DEFAULT_TEMPLATE), "");
        assert_eq!(
            stored_template("  {name} said:  ", DEFAULT_TEMPLATE),
            "{name} said:"
        );
    }
}
