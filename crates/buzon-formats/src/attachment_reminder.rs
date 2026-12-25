// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! The words that say a message carries an attachment, so one sent without any can be asked about.

/// The words looked for until the user writes their own, separated by commas. Most are stems, so
/// that "attach" also finds "attached" and "attachment".
pub const DEFAULT_KEYWORDS: &str = "attach, enclos, allegat, allego, anhang, angehängt, \
beigefügt, adjunt, ci-joint, pièce jointe, pièces jointes, bijlage, bijgevoegd, anexo, anexa, \
załącz, csatol, συνημμέν, вложен, прикреп, прилага";

/// How the editor opens the block holding the message's signature.
const SIGNATURE: &str = "<div class=\"buzon-sig\"";

/// The editor's HTML without its signature blocks. A disclaimer such as "this email and any
/// attachments are confidential" is not the writer saying that something is attached.
pub fn without_signature(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(SIGNATURE) {
        out.push_str(&rest[..at]);
        rest = after_block(&rest[at..]);
    }
    out.push_str(rest);
    out
}

/// What follows the `div` that `html` starts with; nothing, if it is never closed.
fn after_block(html: &str) -> &str {
    let mut depth = 0usize;
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let closing = rest.starts_with("</");
        let name = &rest[if closing { 2 } else { 1 }..];
        let name = name
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .next()
            .unwrap_or_default();
        if name.is_empty() {
            rest = &rest[1..];
            continue;
        }
        let is_div = name.eq_ignore_ascii_case("div");
        rest = &rest[tag_length(rest)..];
        if !is_div {
            continue;
        }
        if !closing {
            depth += 1;
            continue;
        }
        depth = depth.saturating_sub(1);
        if depth == 0 {
            return rest;
        }
    }
    ""
}

/// The length of the tag `html` starts with. A `>` inside a quoted attribute does not end it.
fn tag_length(html: &str) -> usize {
    let mut quote = None;
    let mut after_equals = false;
    for (at, c) in html.char_indices() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            }
            continue;
        }
        match c {
            '>' => return at + 1,
            '"' | '\'' if after_equals => quote = Some(c),
            _ => {}
        }
        after_equals = c == '=' || (after_equals && c.is_ascii_whitespace());
    }
    html.len()
}

fn entries(list: &str) -> impl Iterator<Item = &str> {
    list.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
}

/// The words of a comma-separated list, ready to be searched for.
pub fn keywords(list: &str) -> Vec<String> {
    entries(list).map(str::to_lowercase).collect()
}

/// A comma-separated list as it is kept in the settings.
pub fn normalized(list: &str) -> String {
    entries(list).collect::<Vec<_>>().join(", ")
}

/// The first word of `text` that starts with one of the lower-case `keywords`, in lower case.
/// Lines quoted with `>` are not the writer's own and do not count.
pub fn mentioned(text: &str, keywords: &[String]) -> Option<String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .find_map(|line| {
            let line = line.to_lowercase();
            keywords
                .iter()
                .filter(|keyword| !keyword.is_empty())
                .find_map(|keyword| word_starting_with(&line, keyword))
        })
}

fn word_starting_with(line: &str, start: &str) -> Option<String> {
    let (at, found) = line.match_indices(start).find(|(at, _)| {
        !line[..*at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
    })?;
    let end = at + found.len();
    let rest: usize = line[end..]
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .map(char::len_utf8)
        .sum();
    Some(line[at..end + rest].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_blocks_are_left_out() {
        assert_eq!(
            without_signature(
                r#"a<div class="buzon-sig"><br><div>x</div><!-- </div> --><p title="</div>">y</p></div>b<div class="buzon-sig">z</div>c"#
            ),
            "abc"
        );
        assert_eq!(
            without_signature(r#"a<div class="buzon-sig"><divider></divider></DIV>b"#),
            "ab"
        );
        assert_eq!(
            without_signature(r#"a<div class="buzon-sig">never closed"#),
            "a"
        );
        assert_eq!(
            without_signature("<div>attached</div>"),
            "<div>attached</div>"
        );
    }

    #[test]
    fn lists_are_split_at_commas() {
        assert_eq!(keywords(" A, ,Pièce Jointe,"), ["a", "pièce jointe"]);
        assert_eq!(normalized(" A, ,Pièce Jointe,"), "A, Pièce Jointe");
        assert_eq!(keywords(DEFAULT_KEYWORDS).len(), 21);
        assert_eq!(normalized(DEFAULT_KEYWORDS), DEFAULT_KEYWORDS);
    }

    #[test]
    fn a_word_that_starts_with_a_keyword_is_found() {
        let words = keywords(DEFAULT_KEYWORDS);
        let found = |text| mentioned(text, &words);
        assert_eq!(found("See the Attached.").as_deref(), Some("attached"));
        assert_eq!(
            found("Voir la pièce jointe").as_deref(),
            Some("pièce jointe")
        );
        assert_eq!(found("reattach the hose"), None);
        assert_eq!(found("> attached\n  > anexo\nbye"), None);
        assert_eq!(found("enclosed\r\nattached").as_deref(), Some("enclosed"));
    }
}
