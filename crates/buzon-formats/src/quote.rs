// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Reply/forward quoting, editable-copy HTML sanitization, and plain-text body detection.

use std::collections::HashSet;

use crate::html::escape;
use crate::markdown::plain_text;

const EMPTY_BLOCK_TOKENS: &[&str] = &[
    "<br>",
    "<br/>",
    "<br />",
    "<p></p>",
    "<div></div>",
    "<p><br></p>",
    "<div><br></div>",
    "&nbsp;",
];

const QUOTE_STYLE_PROPERTIES: &[&str] = &[
    "background-color",
    "background",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "border-width",
    "box-sizing",
    "clear",
    "color",
    "direction",
    "display",
    "float",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "height",
    "letter-spacing",
    "line-height",
    "list-style",
    "list-style-position",
    "list-style-type",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "overflow",
    "overflow-wrap",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "vertical-align",
    "visibility",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
];

const ALLOWED_CSS_FUNCTIONS: &[&str] = &["rgb", "rgba", "hsl", "hsla", "calc"];

/// HTML-escape `text` and replace newlines with `<br>`.
pub fn escaped_lines(text: &str) -> String {
    escape(text).replace('\n', "<br>")
}

/// Extract plain text from either raw plain text or an HTML message body.
pub fn message_text(body: &str) -> String {
    if !body.contains('<') {
        body.trim().to_owned()
    } else {
        plain_text(body)
    }
}

/// Build an HTML quoted-original block with attribution line for reply or forward.
pub fn quoted_original(attribution: &str, body: &str) -> String {
    let esc_attr = escaped_lines(attribution);
    if !body.contains('<') {
        let esc_text = escaped_lines(&message_text(body));
        return format!(
            "<p class=\"buzon-quote-attr\">{esc_attr}</p>\
             <blockquote><div style=\"white-space:pre-wrap\">{esc_text}</div></blockquote>"
        );
    }

    let sanitized = sanitize_forward_html(&hard_wrap_plain_regions(body));
    let inner = trim_empty_blocks(&sanitized);
    let has_own_colors =
        inner.contains("color:") || inner.contains("color=\"") || inner.contains("background:");
    let cls = if has_own_colors {
        " class=\"buzon-quote-mail\""
    } else {
        ""
    };
    format!("<p class=\"buzon-quote-attr\">{esc_attr}</p><blockquote{cls}>{inner}</blockquote>")
}

/// Prepare a sanitized editable HTML copy of `body` (without wrapping in `<blockquote>`).
pub fn editable_copy_html(body: &str) -> String {
    if body.contains('<') {
        sanitize_forward_html(&hard_wrap_plain_regions(body))
    } else {
        format!("<p>{}</p>", escaped_lines(&message_text(body)))
    }
}

/// True when any `<style>` rule targets `body` with `white-space:pre-wrap`.
pub fn body_is_pre_wrap(html: &str) -> bool {
    let mut rest = html;
    while let Some(style_start) = rest.find("<style") {
        let after_open = &rest[style_start + "<style".len()..];
        let Some(gt) = after_open.find('>') else {
            return false;
        };
        let body_start = &after_open[gt + 1..];
        let (css, next_rest) = match body_start.find("</style>") {
            Some(end) => (&body_start[..end], &body_start[end + "</style>".len()..]),
            None => (body_start, ""),
        };

        let compact: String = css.chars().filter(|c| !c.is_whitespace()).collect();
        for rule in compact.split('}') {
            let Some((selectors, decls)) = rule.split_once('{') else {
                continue;
            };
            let targets_body = selectors.split(',').any(|sel| sel == "body");
            if targets_body && decls.contains("white-space:pre-wrap") {
                return true;
            }
        }
        rest = next_rest;
    }
    false
}

/// True when `body` represents plain text (raw, `wrap_plain`, or `wrap_fragment` with inline images).
pub fn body_is_plain_text(body: &str) -> bool {
    if !body.contains('<') {
        return !body.trim().is_empty();
    }
    let lower = body.to_ascii_lowercase();
    let Some(body_pos) = lower.find("<body") else {
        return false;
    };
    let Some(gt_rel) = lower[body_pos..].find('>') else {
        return false;
    };
    let open = body_pos + gt_rel + 1;
    let close = lower[open..]
        .rfind("</body>")
        .map(|rel| open + rel)
        .unwrap_or(lower.len());

    let whole = body_is_pre_wrap(body);
    let mut saw_text = whole;
    let mut slice = &lower[open..close];

    while let Some(lt) = slice.find('<') {
        let after = &slice[lt + 1..];
        let Some(gt) = after.find('>') else {
            return false;
        };
        let tag_content = after[..gt].trim();
        let tag_name = tag_content.split_whitespace().next().unwrap_or("");
        match tag_name {
            "a" | "/a" => {}
            "div" => {
                if whole || !tag_content.contains("class=\"buzon-plain\"") {
                    return false;
                }
                saw_text = true;
            }
            "/div" => {
                if whole {
                    return false;
                }
            }
            "img" => {
                if whole || !tag_content.contains("class=\"buzon-inline\"") {
                    return false;
                }
            }
            _ => return false,
        }
        slice = &after[gt + 1..];
    }

    saw_text
}

fn trim_empty_blocks(html: &str) -> &str {
    let mut current = html.trim();
    loop {
        let before = current;
        for tok in EMPTY_BLOCK_TOKENS {
            if let Some(rest) = current.strip_prefix(tok) {
                current = rest.trim_start();
            }
            if let Some(rest) = current.strip_suffix(tok) {
                current = rest.trim_end();
            }
        }
        if current.len() == before.len() {
            return current;
        }
    }
}

fn breaks(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "<br>")
}

fn hard_wrap_plain_regions(html: &str) -> String {
    if body_is_pre_wrap(html) {
        if let Some(body_pos) = html.find("<body") {
            if let Some(gt_rel) = html[body_pos..].find('>') {
                let open = body_pos + gt_rel + 1;
                if let Some(close) = html.rfind("</body>") {
                    if open <= close {
                        return format!(
                            "{}{}{}",
                            &html[..open],
                            breaks(&html[open..close]),
                            &html[close..]
                        );
                    }
                }
            }
        }
        return breaks(html);
    }

    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(marker) = rest.find("class=\"buzon-plain\"") {
        let after_marker = &rest[marker..];
        let Some(gt_rel) = after_marker.find('>') else {
            break;
        };
        let open = marker + gt_rel + 1;
        let Some(close_rel) = rest[open..].find("</div>") else {
            break;
        };
        let close = open + close_rel;
        out.push_str(&rest[..open]);
        out.push_str(&breaks(&rest[open..close]));
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

fn quote_style(style: &str) -> Option<String> {
    let mut kept = String::new();
    for decl in style.split(';') {
        let Some((raw_name, raw_val)) = decl.split_once(':') else {
            continue;
        };
        let name = raw_name.trim().to_ascii_lowercase();
        let val = raw_val.trim();
        if val.is_empty()
            || val.contains('\\')
            || val.contains('<')
            || val.contains('>')
            || !QUOTE_STYLE_PROPERTIES.contains(&name.as_str())
        {
            continue;
        }
        if !css_functions_allowed(val) {
            continue;
        }
        kept.push_str(&name);
        kept.push(':');
        kept.push_str(val);
        kept.push(';');
    }
    (!kept.is_empty()).then_some(kept)
}

fn css_functions_allowed(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b != b'(' {
            continue;
        }
        let mut start = idx;
        while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'-') {
            start -= 1;
        }
        let func = &lower[start..idx];
        if !ALLOWED_CSS_FUNCTIONS.contains(&func) {
            return false;
        }
    }
    true
}

fn body_look(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<body")? + "<body".len();
    let bytes = html.as_bytes();
    let mut pos = start;
    let mut style = String::new();
    let mut bgcolor = String::new();

    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] == b'>' {
            break;
        }
        if bytes[pos] == b'/' && pos + 1 < bytes.len() && bytes[pos + 1] == b'>' {
            break;
        }

        let name_start = pos;
        while pos < bytes.len()
            && !bytes[pos].is_ascii_whitespace()
            && bytes[pos] != b'='
            && bytes[pos] != b'>'
        {
            pos += 1;
        }
        if pos == name_start {
            break;
        }
        let attr_name = html[name_start..pos].to_ascii_lowercase();

        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b'=' {
            continue;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }

        let value = if bytes[pos] == b'"' || bytes[pos] == b'\'' {
            let quote = bytes[pos];
            pos += 1;
            let val_start = pos;
            while pos < bytes.len() && bytes[pos] != quote {
                pos += 1;
            }
            if pos >= bytes.len() {
                return None;
            }
            let slice = &html[val_start..pos];
            pos += 1;
            slice
        } else {
            let val_start = pos;
            while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'>' {
                pos += 1;
            }
            &html[val_start..pos]
        };

        if attr_name == "style" {
            style = value.trim().to_owned();
        } else if attr_name == "bgcolor" {
            bgcolor = value.trim().to_owned();
        }
    }

    let mut combined = String::new();
    if !bgcolor.is_empty() {
        combined.push_str("background-color:");
        combined.push_str(&bgcolor);
        combined.push(';');
    }
    if !style.is_empty() {
        combined.push_str(&style);
        if !combined.ends_with(';') {
            combined.push(';');
        }
    }

    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn sanitize_forward_html(html: &str) -> String {
    let inlined = css_inline::CSSInliner::options()
        .load_remote_stylesheets(false)
        .keep_style_tags(false)
        .keep_link_tags(false)
        .keep_at_rules(false)
        .build()
        .inline(html)
        .unwrap_or_else(|_| html.to_owned());

    let mut builder = ammonia::Builder::default();
    builder
        .add_tags([
            "table", "thead", "tbody", "tfoot", "tr", "td", "th", "font", "center", "u", "span",
            "img",
        ])
        .add_generic_attributes([
            "style",
            "width",
            "height",
            "align",
            "valign",
            "bgcolor",
            "border",
            "cellpadding",
            "cellspacing",
            "color",
            "face",
            "size",
            "colspan",
            "rowspan",
            "dir",
        ])
        .add_tag_attributes("img", ["src", "alt"])
        .add_clean_content_tags(["title"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "data"]))
        .attribute_filter(|element, attribute, value| {
            if attribute == "style" {
                return quote_style(value).map(Into::into);
            }
            if matches!(attribute, "href" | "src") {
                let trimmed = value.trim_start();
                if trimmed.len() >= 5 && trimmed[..5].eq_ignore_ascii_case("data:") {
                    let safe_img = element == "img"
                        && trimmed.len() >= 11
                        && trimmed[..11].eq_ignore_ascii_case("data:image/");
                    return safe_img.then(|| value.into());
                }
            }
            Some(value.into())
        });

    let cleaned = builder.clean(&inlined).to_string();
    let inner = trim_empty_blocks(&cleaned);

    let Some(body_css) = body_look(&inlined) else {
        return inner.to_owned();
    };
    let probe = format!("<div style=\"{}\"></div>", escape(&body_css));
    let wrapper = builder.clean(&probe).to_string();
    if let Some(open) = wrapper.strip_suffix("</div>") {
        if open != "<div>" {
            return format!("{open}{inner}</div>");
        }
    }
    inner.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_plain_and_colored_html_and_nested_quotes() {
        let plain = quoted_original("On May 1, Ada wrote:", "Line 1\nLine 2");
        assert!(plain.contains("buzon-quote-attr"));
        assert!(plain.contains("white-space:pre-wrap"));
        assert!(plain.contains("Line 1<br>Line 2"));

        let html = quoted_original(
            "Ada wrote:",
            "<html><head><title>Drop</title><style>p{color:red}</style></head>\
             <body bgcolor=\"#fff\"><script>bad()</script><p onclick=\"x()\">Hi</p></body></html>",
        );
        assert!(html.contains("class=\"buzon-quote-mail\""));
        assert!(!html.contains("Drop"));
        assert!(!html.contains("bad()"));
        assert!(!html.contains("onclick"));
        assert!(html.contains("background-color:#fff;"));
    }

    #[test]
    fn quote_style_filters_unsafe_properties_and_css_functions() {
        assert_eq!(
            quote_style("color: rgb(1,2,3); position: fixed; background-image: url(x); width: calc(100% - 2px)"),
            Some("color:rgb(1,2,3);width:calc(100% - 2px);".to_owned())
        );
        assert_eq!(quote_style("background: u\\72l(evil)"), None);
    }

    #[test]
    fn detects_plain_text_variants_accurately() {
        assert!(body_is_plain_text("Hello"));
        assert!(!body_is_plain_text("   "));
        assert!(body_is_plain_text(
            "<html><head><style>body{white-space:pre-wrap}</style></head><body>Hi <a href=\"x\">x</a></body></html>"
        ));
        assert!(body_is_plain_text(
            "<html><body><div class=\"buzon-plain\">Hi</div><img class=\"buzon-inline\" src=\"cid:1\"></body></html>"
        ));
        assert!(!body_is_plain_text("<html><body><p>Rich</p></body></html>"));
    }
}
