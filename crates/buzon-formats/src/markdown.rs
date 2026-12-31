// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Markdown-to-HTML email rendering, HTML-to-Markdown conversion, plain-text extraction,
//! outgoing HTML sanitization, and block-formatted HTML pretty-printing.

use std::collections::HashSet;

use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd};

use crate::find_urls::{find_urls, UrlKind};
use crate::html::escape;

const EMAIL_STYLESHEET: &str = concat!(
    "code{background:rgba(128,128,128,0.12);padding:1px 4px;border-radius:4px;",
    "font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:0.95em}",
    "pre{background:rgba(128,128,128,0.12);padding:10px 12px;border-radius:6px;",
    "overflow:auto;white-space:pre-wrap;word-wrap:break-word}",
    "pre code{background:none;padding:0;border-radius:0}",
    "table{border-collapse:collapse;margin:8px 0}",
    "th{border:1px solid rgba(128,128,128,0.45);padding:6px 10px;",
    "background:rgba(128,128,128,0.12);text-align:left}",
    "td{border:1px solid rgba(128,128,128,0.45);padding:6px 10px}",
    "blockquote{margin:0 0 0 8px;padding-left:10px;border-left:3px solid rgba(128,128,128,0.4)}",
    "hr{border:none;border-top:1px solid rgba(128,128,128,0.4);margin:14px 0}",
    "img{max-width:100%;height:auto}",
    "dt{font-weight:600;margin-top:6px}",
    "dd{margin:0 0 4px 20px}",
    "kbd{border:1px solid rgba(128,128,128,0.5);border-radius:4px;padding:0 4px;",
    "font-family:ui-monospace,monospace;font-size:0.9em}",
    "input[type=checkbox]{margin-right:6px}",
    "div.footnote-definition{font-size:0.92em;opacity:0.85}"
);

const MAX_SHORTCODE_LEN: usize = 32;
const MAX_SCRIPT_SPAN_LEN: usize = 32;

const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "blockquote",
    "pre",
    "hr",
    "table",
    "dl",
    "dt",
    "dd",
    "section",
    "article",
    "header",
    "footer",
    "main",
    "aside",
    "figure",
    "figcaption",
    "body",
    "html",
    "form",
    "nav",
    "tr",
    "thead",
    "tbody",
    "tfoot",
];

const PRETTY_BLOCKS: &[&str] = &[
    "p",
    "div",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "ul",
    "ol",
    "li",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "pre",
    "dl",
    "dt",
    "dd",
    "section",
    "article",
];

fn lookup_emoji(code: &str) -> Option<&'static str> {
    Some(match code {
        "smile" => "\u{1F604}",
        "smiley" => "\u{1F603}",
        "grin" => "\u{1F601}",
        "grinning" => "\u{1F600}",
        "joy" => "\u{1F602}",
        "rofl" => "\u{1F923}",
        "sweat_smile" => "\u{1F605}",
        "wink" => "\u{1F609}",
        "blush" => "\u{1F60A}",
        "slightly_smiling_face" => "\u{1F642}",
        "upside_down_face" => "\u{1F643}",
        "relaxed" => "\u{263A}\u{FE0F}",
        "yum" => "\u{1F60B}",
        "sunglasses" => "\u{1F60E}",
        "heart_eyes" => "\u{1F60D}",
        "kissing_heart" => "\u{1F618}",
        "thinking" => "\u{1F914}",
        "neutral_face" => "\u{1F610}",
        "expressionless" => "\u{1F611}",
        "no_mouth" => "\u{1F636}",
        "smirk" => "\u{1F60F}",
        "unamused" => "\u{1F612}",
        "roll_eyes" => "\u{1F644}",
        "grimacing" => "\u{1F62C}",
        "lying_face" => "\u{1F925}",
        "relieved" => "\u{1F60C}",
        "pensive" => "\u{1F614}",
        "sleepy" => "\u{1F62A}",
        "sleeping" => "\u{1F634}",
        "mask" => "\u{1F637}",
        "nauseated_face" => "\u{1F922}",
        "sneezing_face" => "\u{1F927}",
        "dizzy_face" => "\u{1F635}",
        "cowboy_hat_face" => "\u{1F920}",
        "confused" => "\u{1F615}",
        "worried" => "\u{1F61F}",
        "frowning_face" => "\u{2639}\u{FE0F}",
        "open_mouth" => "\u{1F62E}",
        "hushed" => "\u{1F62F}",
        "astonished" => "\u{1F632}",
        "flushed" => "\u{1F633}",
        "fearful" => "\u{1F628}",
        "cold_sweat" => "\u{1F630}",
        "cry" => "\u{1F622}",
        "sob" => "\u{1F62D}",
        "scream" => "\u{1F631}",
        "confounded" => "\u{1F616}",
        "persevere" => "\u{1F623}",
        "disappointed" => "\u{1F61E}",
        "sweat" => "\u{1F613}",
        "weary" => "\u{1F629}",
        "tired_face" => "\u{1F62B}",
        "triumph" => "\u{1F624}",
        "rage" => "\u{1F621}",
        "angry" => "\u{1F620}",
        "innocent" => "\u{1F607}",
        "imp" => "\u{1F47F}",
        "skull" => "\u{1F480}",
        "ghost" => "\u{1F47B}",
        "alien" => "\u{1F47D}",
        "robot" => "\u{1F916}",
        "clown_face" => "\u{1F921}",
        "heart" => "\u{2764}\u{FE0F}",
        "orange_heart" => "\u{1F9E1}",
        "yellow_heart" => "\u{1F49B}",
        "green_heart" => "\u{1F49A}",
        "blue_heart" => "\u{1F499}",
        "purple_heart" => "\u{1F49C}",
        "black_heart" => "\u{1F5A4}",
        "broken_heart" => "\u{1F494}",
        "sparkling_heart" => "\u{1F496}",
        "thumbsup" | "+1" => "\u{1F44D}",
        "thumbsdown" | "-1" => "\u{1F44E}",
        "ok_hand" => "\u{1F44C}",
        "clap" => "\u{1F44F}",
        "raised_hands" => "\u{1F64C}",
        "pray" => "\u{1F64F}",
        "muscle" => "\u{1F4AA}",
        "point_right" => "\u{1F449}",
        "point_left" => "\u{1F448}",
        "point_up" => "\u{261D}\u{FE0F}",
        "point_down" => "\u{1F447}",
        "wave" => "\u{1F44B}",
        "handshake" => "\u{1F91D}",
        "writing_hand" => "\u{270D}\u{FE0F}",
        "eyes" => "\u{1F440}",
        "brain" => "\u{1F9E0}",
        "tada" => "\u{1F389}",
        "confetti_ball" => "\u{1F38A}",
        "balloon" => "\u{1F388}",
        "gift" => "\u{1F381}",
        "trophy" => "\u{1F3C6}",
        "medal" => "\u{1F3C5}",
        "crown" => "\u{1F451}",
        "fire" => "\u{1F525}",
        "star" => "\u{2B50}",
        "star2" => "\u{1F31F}",
        "sparkles" => "\u{2728}",
        "zap" => "\u{26A1}",
        "boom" => "\u{1F4A5}",
        "rainbow" => "\u{1F308}",
        "sunny" => "\u{2600}\u{FE0F}",
        "cloud" => "\u{2601}\u{FE0F}",
        "umbrella" => "\u{2614}",
        "snowflake" => "\u{2744}\u{FE0F}",
        "moon" => "\u{1F314}",
        "earth_africa" => "\u{1F30D}",
        "rocket" => "\u{1F680}",
        "airplane" => "\u{2708}\u{FE0F}",
        "car" => "\u{1F697}",
        "bike" => "\u{1F6B2}",
        "house" => "\u{1F3E0}",
        "office" => "\u{1F3E2}",
        "coffee" => "\u{2615}",
        "tea" => "\u{1F375}",
        "beer" => "\u{1F37A}",
        "wine_glass" => "\u{1F377}",
        "cake" => "\u{1F370}",
        "pizza" => "\u{1F355}",
        "apple" => "\u{1F34E}",
        "bread" => "\u{1F35E}",
        "dog" => "\u{1F436}",
        "cat" => "\u{1F431}",
        "bird" => "\u{1F426}",
        "fish" => "\u{1F41F}",
        "bug" => "\u{1F41B}",
        "bee" => "\u{1F41D}",
        "seedling" => "\u{1F331}",
        "evergreen_tree" => "\u{1F332}",
        "four_leaf_clover" => "\u{1F340}",
        "rose" => "\u{1F339}",
        "sunflower" => "\u{1F33B}",
        "mushroom" => "\u{1F344}",
        "email" => "\u{1F4E7}",
        "envelope" => "\u{2709}\u{FE0F}",
        "inbox_tray" => "\u{1F4E5}",
        "outbox_tray" => "\u{1F4E4}",
        "package" => "\u{1F4E6}",
        "paperclip" => "\u{1F4CE}",
        "pushpin" => "\u{1F4CC}",
        "calendar" => "\u{1F4C5}",
        "clock" => "\u{1F551}",
        "hourglass" => "\u{231B}",
        "alarm_clock" => "\u{23F0}",
        "bell" => "\u{1F514}",
        "mag" => "\u{1F50D}",
        "key" => "\u{1F511}",
        "lock" => "\u{1F512}",
        "unlock" => "\u{1F513}",
        "wrench" => "\u{1F527}",
        "hammer" => "\u{1F528}",
        "gear" => "\u{2699}\u{FE0F}",
        "bulb" | "bulb_off" => "\u{1F4A1}",
        "book" => "\u{1F4D6}",
        "books" => "\u{1F4DA}",
        "memo" => "\u{1F4DD}",
        "pencil2" => "\u{270F}\u{FE0F}",
        "clipboard" => "\u{1F4CB}",
        "chart_with_upwards_trend" => "\u{1F4C8}",
        "chart_with_downwards_trend" => "\u{1F4C9}",
        "bar_chart" => "\u{1F4CA}",
        "computer" => "\u{1F4BB}",
        "iphone" => "\u{1F4F1}",
        "printer" => "\u{1F5A8}\u{FE0F}",
        "moneybag" => "\u{1F4B0}",
        "credit_card" => "\u{1F4B3}",
        "warning" => "\u{26A0}\u{FE0F}",
        "no_entry" => "\u{26D4}",
        "x" => "\u{274C}",
        "white_check_mark" => "\u{2705}",
        "heavy_check_mark" => "\u{2714}\u{FE0F}",
        "ballot_box_with_check" => "\u{2611}\u{FE0F}",
        "question" => "\u{2753}",
        "exclamation" => "\u{2757}",
        "bangbang" => "\u{203C}\u{FE0F}",
        "100" => "\u{1F4AF}",
        "recycle" => "\u{267B}\u{FE0F}",
        "arrow_right" => "\u{27A1}\u{FE0F}",
        "arrow_left" => "\u{2B05}\u{FE0F}",
        "arrow_up" => "\u{2B06}\u{FE0F}",
        "arrow_down" => "\u{2B07}\u{FE0F}",
        "link" => "\u{1F517}",
        "bookmark" => "\u{1F516}",
        _ => return None,
    })
}

fn replace_shortcodes(input: &str) -> String {
    if !input.contains(':') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel) = input[cursor..].find(':') {
        let open = cursor + rel;
        out.push_str(&input[cursor..open]);
        let after = &input[open + 1..];
        if let Some(end_rel) = after.find(':') {
            if (1..=MAX_SHORTCODE_LEN).contains(&end_rel) {
                if let Some(glyph) = lookup_emoji(&after[..end_rel]) {
                    out.push_str(glyph);
                    cursor = open + 1 + end_rel + 1;
                    continue;
                }
            }
        }
        out.push(':');
        cursor = open + 1;
    }
    out.push_str(&input[cursor..]);
    out
}

fn emit_linkified<'a>(chunk: &str, link_depth: usize, out: &mut Vec<Event<'a>>) {
    if chunk.is_empty() {
        return;
    }
    if link_depth > 0 {
        out.push(Event::Text(CowStr::Boxed(
            chunk.to_owned().into_boxed_str(),
        )));
        return;
    }

    let matches = find_urls(chunk);
    if matches.is_empty() {
        out.push(Event::Text(CowStr::Boxed(
            chunk.to_owned().into_boxed_str(),
        )));
        return;
    }

    let mut pos = 0;
    for (start, end, kind) in matches {
        if start > pos {
            out.push(Event::Text(CowStr::Boxed(
                chunk[pos..start].to_owned().into_boxed_str(),
            )));
        }
        let shown = &chunk[start..end];
        let href = match kind {
            UrlKind::Web => shown.to_owned(),
            UrlKind::Bare => format!("https://{shown}"),
            UrlKind::Mail => format!("mailto:{shown}"),
        };
        let html = format!("<a href=\"{}\">{}</a>", escape(&href), escape(shown));
        out.push(Event::InlineHtml(CowStr::Boxed(html.into_boxed_str())));
        pos = end;
    }
    if pos < chunk.len() {
        out.push(Event::Text(CowStr::Boxed(
            chunk[pos..].to_owned().into_boxed_str(),
        )));
    }
}

fn emit_sub_sup_and_links<'a>(segment: &str, link_depth: usize, out: &mut Vec<Event<'a>>) {
    let mut pos = 0;
    let mut plain_start = 0;

    while pos < segment.len() {
        let rest = &segment[pos..];
        let Some(ch) = rest.chars().next() else {
            break;
        };
        let ch_len = ch.len_utf8();
        if (ch == '~' || ch == '^') && !rest[ch_len..].starts_with(ch) {
            if let Some(close_rel) = rest[ch_len..].find(ch) {
                let inner = &rest[ch_len..ch_len + close_rel];
                let valid = !inner.is_empty()
                    && inner.len() <= MAX_SCRIPT_SPAN_LEN
                    && !inner.chars().any(char::is_whitespace)
                    && !inner.ends_with(ch);
                if valid {
                    if pos > plain_start {
                        emit_linkified(&segment[plain_start..pos], link_depth, out);
                    }
                    let tag = if ch == '~' { "sub" } else { "sup" };
                    let html = format!("<{tag}>{}</{tag}>", escape(inner));
                    out.push(Event::InlineHtml(CowStr::Boxed(html.into_boxed_str())));
                    pos += ch_len + close_rel + ch_len;
                    plain_start = pos;
                    continue;
                }
            }
        }
        pos += ch_len;
    }

    if plain_start < segment.len() {
        emit_linkified(&segment[plain_start..], link_depth, out);
    }
}

fn coalesce_text<'a>(iter: impl Iterator<Item = Event<'a>>) -> Vec<Event<'a>> {
    let mut merged: Vec<Event<'a>> = Vec::new();
    for event in iter {
        match (merged.last_mut(), event) {
            (Some(Event::Text(prev)), Event::Text(next)) => {
                let mut combined = String::with_capacity(prev.len() + next.len());
                combined.push_str(prev);
                combined.push_str(&next);
                *prev = CowStr::Boxed(combined.into_boxed_str());
            }
            (_, other) => merged.push(other),
        }
    }
    merged
}

fn extend_events<'a>(events: Vec<Event<'a>>) -> Vec<Event<'a>> {
    let mut out = Vec::with_capacity(events.len());
    let mut code_depth = 0usize;
    let mut link_depth = 0usize;
    let mut mark_open = false;

    for ev in events {
        match ev {
            Event::Start(Tag::CodeBlock(_)) => {
                code_depth += 1;
                out.push(ev);
            }
            Event::End(TagEnd::CodeBlock) => {
                code_depth = code_depth.saturating_sub(1);
                out.push(ev);
            }
            Event::Start(Tag::Link { .. }) => {
                link_depth += 1;
                out.push(ev);
            }
            Event::End(TagEnd::Link) => {
                link_depth = link_depth.saturating_sub(1);
                out.push(ev);
            }
            Event::Text(text) if code_depth == 0 => {
                let with_emoji = replace_shortcodes(&text);
                let mut pieces = with_emoji.split("==").peekable();
                while let Some(piece) = pieces.next() {
                    emit_sub_sup_and_links(piece, link_depth, &mut out);
                    if pieces.peek().is_some() {
                        if mark_open {
                            out.push(Event::InlineHtml(CowStr::Borrowed("</mark>")));
                        } else {
                            out.push(Event::InlineHtml(CowStr::Borrowed(
                                "<mark style=\"background:#fff3a3;color:#000\">",
                            )));
                        }
                        mark_open = !mark_open;
                    }
                }
            }
            other => out.push(other),
        }
    }

    if mark_open {
        out.push(Event::InlineHtml(CowStr::Borrowed("</mark>")));
    }
    out
}

/// Render Markdown into email-safe HTML with inlined styles, emojis, highlights, sub/sup, and autolinks.
pub fn to_html(src: &str) -> String {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_FOOTNOTES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    opts.insert(Options::ENABLE_GFM);
    opts.insert(Options::ENABLE_DEFINITION_LIST);
    opts.insert(Options::ENABLE_SUPERSCRIPT);
    opts.insert(Options::ENABLE_SUBSCRIPT);

    let events = extend_events(coalesce_text(Parser::new_ext(src, opts)));
    let mut raw_html = String::new();
    pulldown_cmark::html::push_html(&mut raw_html, events.into_iter());
    css_inline::inline_fragment(&raw_html, EMAIL_STYLESHEET).unwrap_or(raw_html)
}

// ---------------------------------------------------------------------------
// HTML DOM parsing -> Markdown & Plain text
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum DomNode {
    Text(String),
    Elem {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<DomNode>,
    },
}

fn parse_body_nodes(html: &str) -> Vec<DomNode> {
    let dom = html5ever::parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
        .unwrap_or_default();

    let Some(html_el) = find_child_element(&dom.document, "html") else {
        return Vec::new();
    };
    let Some(body_el) = find_child_element(&html_el, "body") else {
        return Vec::new();
    };
    convert_children(&body_el)
}

fn find_child_element(parent: &Handle, target: &str) -> Option<Handle> {
    for child in parent.children.borrow().iter() {
        if let NodeData::Element { ref name, .. } = child.data {
            if AsRef::<str>::as_ref(&name.local).eq_ignore_ascii_case(target) {
                return Some(child.clone());
            }
        }
    }
    None
}

fn convert_children(parent: &Handle) -> Vec<DomNode> {
    let mut nodes = Vec::new();
    for child in parent.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => {
                nodes.push(DomNode::Text(contents.borrow().to_string()));
            }
            NodeData::Element { name, attrs, .. } => {
                let tag = AsRef::<str>::as_ref(&name.local).to_ascii_lowercase();
                if matches!(tag.as_str(), "script" | "style") {
                    continue;
                }
                let mapped_attrs = attrs
                    .borrow()
                    .iter()
                    .map(|a| {
                        (
                            AsRef::<str>::as_ref(&a.name.local).to_ascii_lowercase(),
                            a.value.to_string(),
                        )
                    })
                    .collect();
                nodes.push(DomNode::Elem {
                    name: tag,
                    attrs: mapped_attrs,
                    children: convert_children(child),
                });
            }
            _ => {}
        }
    }
    nodes
}

fn attr_of<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn is_block_tag(name: &str) -> bool {
    BLOCK_TAGS.contains(&name)
}

fn raw_text_of(nodes: &[DomNode], out: &mut String) {
    for node in nodes {
        match node {
            DomNode::Text(t) => out.push_str(t),
            DomNode::Elem { name, children, .. } => {
                if name == "br" {
                    out.push('\n');
                } else {
                    raw_text_of(children, out);
                }
            }
        }
    }
}

fn find_code_lang(nodes: &[DomNode]) -> Option<String> {
    for node in nodes {
        if let DomNode::Elem {
            name,
            attrs,
            children,
        } = node
        {
            if name == "code" {
                if let Some(cls) = attr_of(attrs, "class") {
                    for tok in cls.split_whitespace() {
                        if let Some(lang) = tok.strip_prefix("language-") {
                            if !lang.is_empty() {
                                return Some(lang.to_owned());
                            }
                        }
                    }
                }
            }
            if let Some(found) = find_code_lang(children) {
                return Some(found);
            }
        }
    }
    None
}

fn collapse_and_escape_md_text(input: &str) -> String {
    let mut collapsed = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch.is_whitespace() && ch != '\u{a0}' {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            prev_space = false;
            if matches!(ch, '\\' | '*' | '`' | '[' | ']' | '<') {
                collapsed.push('\\');
            }
            collapsed.push(ch);
        }
    }
    collapsed
}

fn wrap_inline_marker(inner: String, marker: &str) -> String {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return inner;
    }
    let lead = if inner.starts_with(' ') { " " } else { "" };
    let trail = if inner.ends_with(' ') { " " } else { "" };
    format!("{lead}{marker}{trimmed}{marker}{trail}")
}

fn render_inlines(nodes: &[&DomNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            DomNode::Text(t) => out.push_str(&collapse_and_escape_md_text(t)),
            DomNode::Elem {
                name,
                attrs,
                children,
            } => {
                let child_refs: Vec<&DomNode> = children.iter().collect();
                match name.as_str() {
                    "br" => out.push_str("  \n"),
                    "strong" | "b" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "**"));
                    }
                    "em" | "i" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "*"));
                    }
                    "del" | "s" | "strike" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "~~"));
                    }
                    "mark" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "=="));
                    }
                    "sup" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "^"));
                    }
                    "sub" => {
                        out.push_str(&wrap_inline_marker(render_inlines(&child_refs), "~"));
                    }
                    "code" => {
                        let mut raw = String::new();
                        raw_text_of(children, &mut raw);
                        let delim = if raw.contains('`') { "``" } else { "`" };
                        out.push_str(delim);
                        out.push_str(&raw);
                        out.push_str(delim);
                    }
                    "kbd" => {
                        let mut raw = String::new();
                        raw_text_of(children, &mut raw);
                        out.push_str("<kbd>");
                        out.push_str(&raw);
                        out.push_str("</kbd>");
                    }
                    "img" => {
                        let alt = attr_of(attrs, "alt").unwrap_or("");
                        let src = attr_of(attrs, "src").unwrap_or("");
                        out.push_str(&format!("![{alt}]({src})"));
                    }
                    "a" => {
                        let href = attr_of(attrs, "href").unwrap_or("");
                        let text = render_inlines(&child_refs);
                        let trimmed = text.trim();
                        if href.is_empty() || trimmed.is_empty() {
                            out.push_str(&text);
                        } else if trimmed == href || href == format!("mailto:{trimmed}") {
                            out.push_str(&trimmed.replace('\\', ""));
                        } else {
                            out.push_str(&format!("[{trimmed}]({href})"));
                        }
                    }
                    _ => out.push_str(&render_inlines(&child_refs)),
                }
            }
        }
    }
    out
}

fn render_blocks(nodes: &[&DomNode]) -> String {
    let mut blocks: Vec<String> = Vec::new();
    let mut pending: Vec<&DomNode> = Vec::new();

    let flush_pending = |pending: &mut Vec<&DomNode>, blocks: &mut Vec<String>| {
        if pending.is_empty() {
            return;
        }
        let rendered = render_inlines(pending);
        pending.clear();
        let trimmed = rendered.trim_matches([' ', '\n']);
        if !trimmed.is_empty() {
            blocks.push(trimmed.to_owned());
        }
    };

    for &node in nodes {
        let is_blk = matches!(node, DomNode::Elem { name, .. } if is_block_tag(name));
        if is_blk {
            flush_pending(&mut pending, &mut blocks);
            let rendered = render_single_block(node);
            if !rendered.is_empty() {
                blocks.push(rendered);
            }
        } else {
            pending.push(node);
        }
    }
    flush_pending(&mut pending, &mut blocks);
    blocks.join("\n\n")
}

fn render_single_block(node: &DomNode) -> String {
    let DomNode::Elem {
        name,
        attrs,
        children,
    } = node
    else {
        return String::new();
    };
    let child_refs: Vec<&DomNode> = children.iter().collect();

    match name.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = (name.as_bytes()[1] - b'0') as usize;
            let text = render_inlines(&child_refs);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return String::new();
            }
            let hashes = "#".repeat(level);
            match attr_of(attrs, "id").filter(|id| !id.is_empty()) {
                Some(id) => format!("{hashes} {trimmed} {{#{id}}}"),
                None => format!("{hashes} {trimmed}"),
            }
        }
        "hr" => "---".to_owned(),
        "pre" => {
            let lang = find_code_lang(children).unwrap_or_default();
            let mut raw = String::new();
            raw_text_of(children, &mut raw);
            let trimmed = raw.trim_matches('\n');
            let fence = if trimmed.contains("```") {
                "````"
            } else {
                "```"
            };
            format!("{fence}{lang}\n{trimmed}\n{fence}")
        }
        "blockquote" => {
            let style_flat = attr_of(attrs, "style")
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase();
            let inner = render_blocks(&child_refs);
            if style_flat.contains("border:none") {
                return inner;
            }
            if inner.is_empty() {
                return String::new();
            }
            inner
                .lines()
                .map(|line| {
                    if line.is_empty() {
                        ">".to_owned()
                    } else {
                        format!("> {line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
        "ul" | "ol" => {
            let ordered = name == "ol";
            let mut counter: usize = attr_of(attrs, "start")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(1);
            let mut items = Vec::new();
            for child in children {
                let DomNode::Elem {
                    name: cname,
                    children: li_kids,
                    ..
                } = child
                else {
                    continue;
                };
                if cname != "li" {
                    continue;
                }
                let marker = if ordered {
                    let m = format!("{counter}. ");
                    counter += 1;
                    m
                } else {
                    "- ".to_owned()
                };
                let mut task_box = "";
                let mut body_nodes: Vec<&DomNode> = Vec::new();
                for kid in li_kids {
                    if let DomNode::Elem {
                        name: kname,
                        attrs: kattrs,
                        ..
                    } = kid
                    {
                        if kname == "input"
                            && attr_of(kattrs, "type")
                                .is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
                        {
                            task_box = if attr_of(kattrs, "checked").is_some() {
                                "[x] "
                            } else {
                                "[ ] "
                            };
                            continue;
                        }
                    }
                    body_nodes.push(kid);
                }
                let body = render_blocks(&body_nodes);
                let indent = " ".repeat(marker.chars().count());
                let mut lines = body.lines();
                let first = lines.next().unwrap_or("");
                let mut item_out = format!("{marker}{task_box}{first}");
                for line in lines {
                    item_out.push('\n');
                    if !line.is_empty() {
                        item_out.push_str(&indent);
                        item_out.push_str(line);
                    }
                }
                items.push(item_out);
            }
            items.join("\n")
        }
        "dl" => {
            let mut out = String::new();
            for child in children {
                let DomNode::Elem {
                    name: cname,
                    children: ckids,
                    ..
                } = child
                else {
                    continue;
                };
                let refs: Vec<&DomNode> = ckids.iter().collect();
                let text = render_inlines(&refs);
                let trimmed = text.trim();
                if cname == "dt" {
                    if !out.is_empty() {
                        out.push_str("\n\n");
                    }
                    out.push_str(trimmed);
                } else if cname == "dd" {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(": ");
                    out.push_str(trimmed);
                }
            }
            out
        }
        "dt" => render_inlines(&child_refs).trim().to_owned(),
        "dd" => format!(": {}", render_inlines(&child_refs).trim()),
        "table" => render_table(children),
        _ => render_blocks(&child_refs),
    }
}

#[derive(Clone, Copy)]
enum ColAlign {
    Default,
    Left,
    Center,
    Right,
}

fn detect_cell_align(attrs: &[(String, String)]) -> ColAlign {
    let style = attr_of(attrs, "style").unwrap_or("").to_ascii_lowercase();
    let align = attr_of(attrs, "align").unwrap_or("").to_ascii_lowercase();
    for (needle, variant) in [
        ("center", ColAlign::Center),
        ("right", ColAlign::Right),
        ("left", ColAlign::Left),
    ] {
        if style.contains(&format!("text-align: {needle}"))
            || style.contains(&format!("text-align:{needle}"))
            || align == needle
        {
            return variant;
        }
    }
    ColAlign::Default
}

fn collect_table_rows(
    nodes: &[DomNode],
    rows: &mut Vec<Vec<String>>,
    aligns: &mut Vec<ColAlign>,
    has_header: &mut bool,
) {
    for node in nodes {
        let DomNode::Elem { name, children, .. } = node else {
            continue;
        };
        match name.as_str() {
            "thead" => {
                *has_header = true;
                collect_table_rows(children, rows, aligns, has_header);
            }
            "tr" => {
                let is_first = rows.is_empty();
                let mut cells = Vec::new();
                for cell in children {
                    let DomNode::Elem {
                        name: cname,
                        attrs: cattrs,
                        children: ckids,
                    } = cell
                    else {
                        continue;
                    };
                    if cname == "td" || cname == "th" {
                        if cname == "th" && is_first {
                            *has_header = true;
                        }
                        if is_first {
                            aligns.push(detect_cell_align(cattrs));
                        }
                        let refs: Vec<&DomNode> = ckids.iter().collect();
                        let text = render_inlines(&refs)
                            .trim()
                            .replace('\n', " ")
                            .replace('|', "\\|");
                        cells.push(text);
                    }
                }
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
            "table" => {}
            _ => collect_table_rows(children, rows, aligns, has_header),
        }
    }
}

fn render_table(children: &[DomNode]) -> String {
    let mut rows = Vec::new();
    let mut aligns = Vec::new();
    let mut has_header = false;
    collect_table_rows(children, &mut rows, &mut aligns, &mut has_header);

    let max_cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if max_cols == 0 {
        return String::new();
    }
    for row in &mut rows {
        row.resize(max_cols, String::new());
    }
    aligns.resize(max_cols, ColAlign::Default);

    let format_row = |cells: &[String]| -> String { format!("| {} |", cells.join(" | ")) };
    let sep_row = |col_aligns: &[ColAlign]| -> String {
        let parts: Vec<&str> = col_aligns
            .iter()
            .map(|a| match a {
                ColAlign::Default => "---",
                ColAlign::Left => ":---",
                ColAlign::Center => ":---:",
                ColAlign::Right => "---:",
            })
            .collect();
        format!("| {} |", parts.join(" | "))
    };

    let mut lines = Vec::new();
    if has_header {
        lines.push(format_row(&rows[0]));
        lines.push(sep_row(&aligns));
        for row in rows.iter().skip(1) {
            lines.push(format_row(row));
        }
    } else {
        let empty = vec![String::new(); max_cols];
        let defaults = vec![ColAlign::Default; max_cols];
        lines.push(format_row(&empty));
        lines.push(sep_row(&defaults));
        for row in &rows {
            lines.push(format_row(row));
        }
    }
    lines.join("\n")
}

/// Convert an HTML message fragment or document into Markdown.
pub fn from_html(html: &str) -> String {
    let nodes = parse_body_nodes(html);
    let refs: Vec<&DomNode> = nodes.iter().collect();
    render_blocks(&refs).trim_matches('\n').to_owned()
}

/// Alias for [`from_html`] used when generating plain-text multipart alternatives.
pub fn html_to_text(html: &str) -> String {
    from_html(html)
}

fn walk_plain_text(nodes: &[DomNode], in_pre: bool, out: &mut String) {
    for node in nodes {
        match node {
            DomNode::Text(t) => {
                if in_pre {
                    out.push_str(t);
                } else {
                    for ch in t.chars() {
                        if ch.is_whitespace() {
                            if !out.is_empty() && !out.ends_with([' ', '\n']) {
                                out.push(' ');
                            }
                        } else {
                            out.push(ch);
                        }
                    }
                }
            }
            DomNode::Elem { name, children, .. } => {
                if name == "br" {
                    out.push('\n');
                } else if is_block_tag(name) {
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    walk_plain_text(children, in_pre || name == "pre", out);
                    if name == "p" {
                        out.push_str("\n\n");
                    } else {
                        out.push('\n');
                    }
                } else {
                    walk_plain_text(children, in_pre, out);
                }
            }
        }
    }
}

/// Extract normalized plain text from HTML for previews and quoting.
pub fn plain_text(html: &str) -> String {
    let nodes = parse_body_nodes(html);
    let mut raw = String::new();
    walk_plain_text(&nodes, false, &mut raw);

    let mut lines: Vec<&str> = Vec::new();
    let mut prev_blank = true;
    for line in raw.lines() {
        let trimmed = line.trim_matches([' ', '\u{a0}']);
        if trimmed.is_empty() {
            if !prev_blank {
                lines.push("");
                prev_blank = true;
            }
        } else {
            lines.push(trimmed);
            prev_blank = false;
        }
    }
    lines.join("\n").trim().to_owned()
}

/// Sanitize outgoing HTML produced by the composer while retaining safe rich-mail formatting.
pub fn sanitize_outgoing(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder
        .add_tags([
            "table",
            "thead",
            "tbody",
            "tfoot",
            "tr",
            "td",
            "th",
            "font",
            "center",
            "u",
            "span",
            "img",
            "mark",
            "sup",
            "sub",
            "del",
            "ins",
            "kbd",
            "samp",
            "var",
            "dl",
            "dt",
            "dd",
            "figure",
            "figcaption",
            "input",
            "section",
            "article",
            "details",
            "summary",
            "small",
            "big",
        ])
        .add_generic_attributes([
            "style",
            "class",
            "id",
            "align",
            "valign",
            "width",
            "height",
            "bgcolor",
            "border",
            "cellpadding",
            "cellspacing",
            "color",
            "face",
            "size",
            "colspan",
            "rowspan",
            "start",
            "dir",
            "lang",
        ])
        .add_tag_attributes("img", ["src", "alt", "width", "height", "title"])
        .add_tag_attributes("input", ["type", "checked", "disabled"])
        .url_schemes(HashSet::from([
            "http", "https", "mailto", "tel", "data", "cid",
        ]))
        .link_rel(None);
    builder.clean(html).to_string()
}

/// Format HTML onto one line per block element for readable source editing.
pub fn pretty_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len() + 32);
    let mut cursor = 0;

    while let Some(rel) = html[cursor..].find('<') {
        let start = cursor + rel;
        out.push_str(&html[cursor..start]);

        let rest = &html[start..];
        if rest.starts_with("<pre") {
            let end = rest
                .find("</pre>")
                .map(|i| start + i + "</pre>".len())
                .unwrap_or(html.len());
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&html[start..end]);
            out.push('\n');
            cursor = end;
            continue;
        }

        let Some(gt_rel) = rest.find('>') else {
            out.push_str(rest);
            cursor = html.len();
            break;
        };
        let tag_slice = &rest[..=gt_rel];
        let after_lt = tag_slice.trim_start_matches('<');
        let closing = after_lt.starts_with('/');
        let tag_name: String = after_lt
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        let is_blk = PRETTY_BLOCKS.contains(&tag_name.as_str());

        if is_blk && !closing && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(tag_slice);
        if is_blk && closing {
            out.push('\n');
        }
        cursor = start + gt_rel + 1;
    }

    if cursor < html.len() {
        out.push_str(&html[cursor..]);
    }

    let mut cleaned = String::with_capacity(out.len());
    for line in out.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() && cleaned.ends_with("\n\n") {
            continue;
        }
        cleaned.push_str(trimmed);
        cleaned.push('\n');
    }
    cleaned.trim_matches('\n').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_html_renders_emojis_highlights_sub_sup_links_and_inline_styles() {
        let html =
            to_html("Hi :rocket: ==note== H~2~O X^2^ visit www.example.com and `code :smile:`");
        assert!(html.contains("\u{1F680}"));
        assert!(html.contains("<mark"));
        assert!(html.contains("H<sub>2</sub>O"));
        assert!(html.contains("X<sup>2</sup>"));
        assert!(html.contains("href=\"https://www.example.com\""));
        assert!(html.contains(":smile:"));
        assert!(html.contains("font-family:"));
    }

    #[test]
    fn from_html_and_plain_text_handle_blocks_tables_lists_and_scripts() {
        let src = "<html><body><script>evil()</script><h1>Title</h1><p>Hello <b>world</b></p>\
                   <ul><li><input type=\"checkbox\" checked>Done</li></ul>\
                   <table><thead><tr><th align=\"right\">N</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>\
                   </body></html>";
        let md = from_html(src);
        assert!(!md.contains("evil"));
        assert!(md.contains("# Title"));
        assert!(md.contains("Hello **world**"));
        assert!(md.contains("- [x] Done"));
        assert!(md.contains("| ---: |"));

        let text = plain_text(src);
        assert!(text.contains("Title"));
        assert!(text.contains("Hello world"));
        assert!(!text.contains("evil"));
    }

    #[test]
    fn sanitize_outgoing_strips_script_and_keeps_cid_images() {
        let clean = sanitize_outgoing(
            "<p onclick=\"alert(1)\"><script>x()</script><img src=\"cid:img1\" alt=\"pic\"></p>",
        );
        assert!(!clean.contains("script"));
        assert!(!clean.contains("onclick"));
        assert!(clean.contains("cid:img1"));
    }

    #[test]
    fn pretty_html_separates_blocks_and_preserves_pre() {
        let out = pretty_html("<p>One</p><pre>a\n  b</pre><p>Two</p>");
        assert_eq!(out, "<p>One</p>\n<pre>a\n  b</pre>\n<p>Two</p>");
    }
}
