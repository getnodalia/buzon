// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Header field bodies as mail carries them (RFC 5322).

/// A header's value on one line (§2.2.3): the lines it was folded over are joined with one space
/// each, and the white space around them goes.
pub fn unfold(value: &str) -> String {
    value
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::unfold;

    #[test]
    fn folded_lines_are_joined() {
        assert_eq!(unfold(" <a@b>,\r\n\t<c@d>\r\n"), "<a@b>, <c@d>");
        assert_eq!(unfold("a  b\n\n c"), "a  b c");
        assert_eq!(unfold("\r\n"), "");
    }
}
