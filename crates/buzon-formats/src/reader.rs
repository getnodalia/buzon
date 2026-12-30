// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Reader View HTML extraction, hidden-node filtering, tree tidying, and clean stylesheet rendering.

use html5ever::tendril::TendrilSink;
use html5ever::Attribute;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use crate::html::escape;

const DROPPED_SUBTREE_TAGS: &[&str] = &[
    "script", "style", "head", "title", "meta", "link", "template", "noscript", "iframe", "frame",
    "frameset", "object", "embed", "applet", "svg", "math", "canvas", "form", "input", "button",
    "select", "textarea", "option", "datalist", "map", "area", "base", "audio", "video", "source",
    "track", "picture", "o:p", "xml", "colgroup", "col",
];

const KEPT_CLASSES: &[&str] = &[
    "gmail_quote",
    "gmail_signature",
    "moz-signature",
    "buzon-quote-attr",
    "buzon-plain",
    "yahoo_quoted",
];

const KEPT_IDS: &[&str] = &["divRplyFwdMsg", "Signature"];

const LAYOUT_CELL_BLOCKERS: &[&str] = &[
    "table",
    "div",
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "img",
    "blockquote",
    "pre",
    "hr",
    "center",
];

const BLOCK_OUT_TAGS: &[&str] = &[
    "div",
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "dl",
    "dt",
    "dd",
    "blockquote",
    "pre",
    "hr",
    "table",
    "tr",
    "td",
    "th",
    "figure",
    "figcaption",
];

const VOID_OUT_TAGS: &[&str] = &["br", "hr", "img"];

#[derive(Debug, Clone)]
enum Out {
    Text(String),
    Elem(OutElem),
}

#[derive(Debug, Clone)]
struct OutElem {
    tag: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Out>,
}

impl Out {
    fn is_block(&self) -> bool {
        matches!(self, Out::Elem(e) if e.is_block())
    }

    fn is_br(&self) -> bool {
        matches!(self, Out::Elem(e) if e.tag == "br")
    }

    fn is_blank_text(&self) -> bool {
        matches!(self, Out::Text(t) if is_blank_str(t))
    }

    fn has_content(&self) -> bool {
        match self {
            Out::Text(t) => !is_blank_str(t),
            Out::Elem(e) => e.has_content(),
        }
    }

    fn write(&self, buf: &mut String) {
        match self {
            Out::Text(t) => buf.push_str(&escape(t)),
            Out::Elem(e) => {
                buf.push('<');
                buf.push_str(&e.tag);
                for (k, v) in &e.attrs {
                    buf.push(' ');
                    buf.push_str(k);
                    buf.push_str("=\"");
                    buf.push_str(&escape(v));
                    buf.push('"');
                }
                buf.push('>');
                if VOID_OUT_TAGS.contains(&e.tag.as_str()) {
                    return;
                }
                for kid in &e.kids {
                    kid.write(buf);
                }
                buf.push_str("</");
                buf.push_str(&e.tag);
                buf.push('>');
            }
        }
    }
}

impl OutElem {
    fn is_block(&self) -> bool {
        BLOCK_OUT_TAGS.contains(&self.tag.as_str())
    }

    fn keeps_space(&self) -> bool {
        self.tag == "pre"
            || self
                .attrs
                .iter()
                .any(|(k, v)| k == "class" && v.split_whitespace().any(|c| c == "buzon-plain"))
    }

    fn has_content(&self) -> bool {
        if matches!(self.tag.as_str(), "img" | "hr") {
            return true;
        }
        if self.tag == "br" {
            return false;
        }
        self.kids.iter().any(Out::has_content)
    }

    fn empty_shell(&self) -> Self {
        Self {
            tag: self.tag.clone(),
            attrs: self.attrs.clone(),
            kids: Vec::new(),
        }
    }
}

fn is_blank_str(s: &str) -> bool {
    s.chars().all(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '\u{a0}'
                    | '\u{200b}'
                    | '\u{200c}'
                    | '\u{200d}'
                    | '\u{feff}'
                    | '\u{ad}'
                    | '\u{2007}'
                    | '\u{202f}'
            )
    })
}

/// True when an HTML element's attributes hide it visually (e.g. `hidden`, `display:none`, zero-size clipped preheaders).
pub fn is_hidden(attrs: &[Attribute]) -> bool {
    let mut style_str: Option<String> = None;
    for attr in attrs {
        let name: &str = &attr.name.local;
        if name.eq_ignore_ascii_case("hidden") {
            return true;
        }
        if name.eq_ignore_ascii_case("style") {
            style_str = Some(attr.value.to_string());
        }
    }

    let Some(style) = style_str else {
        return false;
    };

    let mut display = String::new();
    let mut visibility = String::new();
    let mut mso_hide = String::new();
    let mut opacity = String::new();
    let mut overflow = String::new();
    let mut max_height = String::new();
    let mut height = String::new();
    let mut width = String::new();

    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let mut val = v.trim().to_ascii_lowercase();
        if let Some(stripped) = val.strip_suffix("!important") {
            val = stripped.trim().to_owned();
        }
        match key.as_str() {
            "display" => display = val,
            "visibility" => visibility = val,
            "mso-hide" => mso_hide = val,
            "opacity" => opacity = val,
            "overflow" => overflow = val,
            "max-height" => max_height = val,
            "height" => height = val,
            "width" => width = val,
            _ => {}
        }
    }

    if display == "none" || visibility == "hidden" || mso_hide == "all" {
        return true;
    }
    if !opacity.is_empty() && opacity.parse::<f64>().ok() == Some(0.0) {
        return true;
    }
    if overflow == "hidden"
        && (is_zero_css_length(&max_height)
            || is_zero_css_length(&height)
            || is_zero_css_length(&width))
    {
        return true;
    }
    false
}

fn is_zero_css_length(val: &str) -> bool {
    let trimmed = val.trim();
    let num_end = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    let num = &trimmed[..num_end];
    !num.is_empty() && num.parse::<f64>().ok() == Some(0.0)
}

fn get_attr(attrs: &[Attribute], key: &str) -> Option<String> {
    attrs
        .iter()
        .find(|a| AsRef::<str>::as_ref(&a.name.local).eq_ignore_ascii_case(key))
        .map(|a| a.value.to_string())
}

fn parse_px(raw: &str) -> Option<f64> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let num = trimmed.strip_suffix("px").unwrap_or(&trimmed).trim();
    if num.is_empty() {
        return None;
    }
    num.parse::<f64>().ok()
}

fn css_dim_px(style: &str, prop: &str) -> Option<f64> {
    let mut found = None;
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case(prop) {
            let mut val = v.trim().to_ascii_lowercase();
            if let Some(stripped) = val.strip_suffix("!important") {
                val = stripped.trim().to_owned();
            }
            if let Some(px) = parse_px(&val) {
                found = Some(px);
            }
        }
    }
    found
}

fn extract_kept_markers(attrs: &[Attribute]) -> Vec<(String, String)> {
    let mut kept = Vec::new();
    if let Some(cls) = get_attr(attrs, "class") {
        let matched: Vec<&str> = cls
            .split_whitespace()
            .filter(|tok| KEPT_CLASSES.contains(tok))
            .collect();
        if !matched.is_empty() {
            kept.push(("class".to_owned(), matched.join(" ")));
        }
    }
    if let Some(id) = get_attr(attrs, "id") {
        let trimmed = id.trim();
        if KEPT_IDS.contains(&trimmed) {
            kept.push(("id".to_owned(), trimmed.to_owned()));
        }
    }
    kept
}

fn has_buzon_plain(attrs: &[Attribute]) -> bool {
    get_attr(attrs, "class").is_some_and(|c| c.split_whitespace().any(|tok| tok == "buzon-plain"))
}

fn is_valid_link_href(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (scheme, _) = trimmed.split_once(':')?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
    {
        return None;
    }
    let lower = scheme.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "javascript" | "vbscript" | "data" | "file" | "blob"
    ) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn is_valid_image_src(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("cid:")
        || lower.starts_with("data:image/")
    {
        Some(trimmed.to_owned())
    } else {
        None
    }
}

fn subtree_has_layout_blocker(node: &Handle) -> bool {
    for child in node.children.borrow().iter() {
        if let NodeData::Element { ref name, .. } = child.data {
            let tag = AsRef::<str>::as_ref(&name.local).to_ascii_lowercase();
            if LAYOUT_CELL_BLOCKERS.contains(&tag.as_str()) {
                return true;
            }
            if subtree_has_layout_blocker(child) {
                return true;
            }
        }
    }
    false
}

fn is_data_table(table: &Handle) -> bool {
    let mut rows = 0usize;
    let mut max_cells = 0usize;
    let mut saw_th = false;

    let mut row_handles = Vec::new();
    for child in table.children.borrow().iter() {
        if let NodeData::Element { ref name, .. } = child.data {
            let tag = AsRef::<str>::as_ref(&name.local).to_ascii_lowercase();
            if tag == "tr" {
                row_handles.push(child.clone());
            } else if matches!(tag.as_str(), "thead" | "tbody" | "tfoot") {
                for sub in child.children.borrow().iter() {
                    if let NodeData::Element {
                        name: ref sub_name, ..
                    } = sub.data
                    {
                        if AsRef::<str>::as_ref(&sub_name.local).eq_ignore_ascii_case("tr") {
                            row_handles.push(sub.clone());
                        }
                    }
                }
            }
        }
    }

    for tr in row_handles {
        rows += 1;
        let mut cells = 0usize;
        for cell in tr.children.borrow().iter() {
            if let NodeData::Element { ref name, .. } = cell.data {
                let tag = AsRef::<str>::as_ref(&name.local).to_ascii_lowercase();
                if tag == "th" || tag == "td" {
                    if tag == "th" {
                        saw_th = true;
                    }
                    if subtree_has_layout_blocker(cell) {
                        return false;
                    }
                    cells += 1;
                }
            }
        }
        if cells > max_cells {
            max_cells = cells;
        }
    }

    saw_th || (rows >= 2 && max_cells >= 2)
}

fn collapse_html_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = false;
    for ch in text.chars() {
        if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            prev_ws = false;
            out.push(ch);
        }
    }
    out
}

fn walk(node: &Handle, pre: bool, in_link: bool, in_data_table: bool, out: &mut Vec<Out>) {
    match &node.data {
        NodeData::Document => {
            for child in node.children.borrow().iter() {
                walk(child, pre, in_link, in_data_table, out);
            }
        }
        NodeData::Text { contents } => {
            let text = contents.borrow();
            let piece = if pre {
                text.to_string()
            } else {
                collapse_html_ws(&text)
            };
            if !piece.is_empty() {
                out.push(Out::Text(piece));
            }
        }
        NodeData::Element { name, attrs, .. } => {
            let attrs_ref = attrs.borrow();
            let tag = AsRef::<str>::as_ref(&name.local).to_ascii_lowercase();
            if DROPPED_SUBTREE_TAGS.contains(&tag.as_str()) || is_hidden(&attrs_ref) {
                return;
            }

            let markers = extract_kept_markers(&attrs_ref);

            match tag.as_str() {
                "br" => out.push(Out::Elem(OutElem {
                    tag: "br".to_owned(),
                    attrs: Vec::new(),
                    kids: Vec::new(),
                })),
                "hr" => out.push(Out::Elem(OutElem {
                    tag: "hr".to_owned(),
                    attrs: Vec::new(),
                    kids: Vec::new(),
                })),
                "img" => {
                    let Some(src) =
                        get_attr(&attrs_ref, "src").and_then(|s| is_valid_image_src(&s))
                    else {
                        return;
                    };
                    let style = get_attr(&attrs_ref, "style").unwrap_or_default();
                    let w = css_dim_px(&style, "width")
                        .or_else(|| get_attr(&attrs_ref, "width").and_then(|v| parse_px(&v)));
                    let h = css_dim_px(&style, "height")
                        .or_else(|| get_attr(&attrs_ref, "height").and_then(|v| parse_px(&v)));
                    if w.is_some_and(|v| v <= 2.0) || h.is_some_and(|v| v <= 2.0) {
                        return;
                    }
                    let mut img_attrs = vec![("src".to_owned(), src)];
                    if let Some(alt) = get_attr(&attrs_ref, "alt") {
                        let trimmed = alt.trim();
                        if !trimmed.is_empty() {
                            img_attrs.push(("alt".to_owned(), trimmed.to_owned()));
                        }
                    }
                    out.push(Out::Elem(OutElem {
                        tag: "img".to_owned(),
                        attrs: img_attrs,
                        kids: Vec::new(),
                    }));
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "ol" | "li" | "dl" | "dt"
                | "dd" | "figure" => {
                    emit_wrapped(node, &tag, markers, pre, in_link, in_data_table, out);
                }
                "ul" | "menu" => {
                    emit_wrapped(node, "ul", markers, pre, in_link, in_data_table, out);
                }
                "figcaption" | "caption" => {
                    emit_wrapped(
                        node,
                        "figcaption",
                        markers,
                        pre,
                        in_link,
                        in_data_table,
                        out,
                    );
                }
                "blockquote" => {
                    let style_flat: String = get_attr(&attrs_ref, "style")
                        .unwrap_or_default()
                        .chars()
                        .filter(|c| !c.is_whitespace())
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if style_flat.contains("border:none") {
                        emit_wrapped(node, "div", markers, pre, in_link, in_data_table, out);
                    } else {
                        let mut bq_attrs = markers;
                        if get_attr(&attrs_ref, "type")
                            .is_some_and(|t| t.trim().eq_ignore_ascii_case("cite"))
                        {
                            bq_attrs.push(("type".to_owned(), "cite".to_owned()));
                        }
                        emit_wrapped(
                            node,
                            "blockquote",
                            bq_attrs,
                            pre,
                            in_link,
                            in_data_table,
                            out,
                        );
                    }
                }
                "pre" | "listing" | "xmp" | "plaintext" => {
                    emit_wrapped(node, "pre", markers, true, in_link, in_data_table, out);
                }
                "table" => {
                    let data_tbl = is_data_table(node);
                    let out_tag = if data_tbl { "table" } else { "div" };
                    emit_wrapped(node, out_tag, markers, pre, in_link, data_tbl, out);
                }
                "thead" | "tbody" | "tfoot" => {
                    for child in node.children.borrow().iter() {
                        walk(child, pre, in_link, in_data_table, out);
                    }
                }
                "tr" => {
                    if in_data_table {
                        emit_wrapped(node, "tr", markers, pre, in_link, in_data_table, out);
                    } else {
                        for child in node.children.borrow().iter() {
                            walk(child, pre, in_link, in_data_table, out);
                        }
                    }
                }
                "td" | "th" => {
                    let out_tag = if in_data_table { tag.as_str() } else { "div" };
                    emit_wrapped(node, out_tag, markers, pre, in_link, in_data_table, out);
                }
                "body" | "html" => {
                    if has_buzon_plain(&attrs_ref) {
                        emit_wrapped(node, "div", markers, true, in_link, in_data_table, out);
                    } else {
                        for child in node.children.borrow().iter() {
                            walk(child, pre, in_link, in_data_table, out);
                        }
                    }
                }
                "div" | "section" | "article" | "main" | "header" | "footer" | "aside" | "nav"
                | "center" | "address" | "details" | "summary" | "fieldset" | "legend" => {
                    let keep_pre = pre || has_buzon_plain(&attrs_ref);
                    emit_wrapped(node, "div", markers, keep_pre, in_link, in_data_table, out);
                }
                "a" => {
                    let href = if in_link {
                        None
                    } else {
                        get_attr(&attrs_ref, "href").and_then(|h| is_valid_link_href(&h))
                    };
                    if let Some(valid_href) = href {
                        let mut a_attrs = vec![("href".to_owned(), valid_href)];
                        if let Some(title) = get_attr(&attrs_ref, "title") {
                            let trimmed = title.trim();
                            if !trimmed.is_empty() {
                                a_attrs.push(("title".to_owned(), trimmed.to_owned()));
                            }
                        }
                        emit_wrapped(node, "a", a_attrs, pre, true, in_data_table, out);
                    } else {
                        for child in node.children.borrow().iter() {
                            walk(child, pre, in_link, in_data_table, out);
                        }
                    }
                }
                "strong" | "b" => {
                    emit_wrapped(node, "strong", Vec::new(), pre, in_link, in_data_table, out);
                }
                "em" | "i" | "cite" | "var" | "dfn" => {
                    emit_wrapped(node, "em", Vec::new(), pre, in_link, in_data_table, out);
                }
                "u" | "ins" => {
                    emit_wrapped(node, "u", Vec::new(), pre, in_link, in_data_table, out);
                }
                "s" | "strike" | "del" => {
                    emit_wrapped(node, "s", Vec::new(), pre, in_link, in_data_table, out);
                }
                "sub" | "sup" | "mark" | "small" | "q" => {
                    emit_wrapped(node, &tag, Vec::new(), pre, in_link, in_data_table, out);
                }
                "code" | "kbd" | "samp" | "tt" => {
                    emit_wrapped(node, "code", Vec::new(), pre, in_link, in_data_table, out);
                }
                "abbr" => {
                    let mut ab_attrs = Vec::new();
                    if let Some(title) = get_attr(&attrs_ref, "title") {
                        let trimmed = title.trim();
                        if !trimmed.is_empty() {
                            ab_attrs.push(("title".to_owned(), trimmed.to_owned()));
                        }
                    }
                    emit_wrapped(node, "abbr", ab_attrs, pre, in_link, in_data_table, out);
                }
                _ => {
                    for child in node.children.borrow().iter() {
                        walk(child, pre, in_link, in_data_table, out);
                    }
                }
            }
        }
        _ => {}
    }
}

fn emit_wrapped(
    node: &Handle,
    tag: &str,
    attrs: Vec<(String, String)>,
    pre: bool,
    in_link: bool,
    in_data_table: bool,
    out: &mut Vec<Out>,
) {
    let mut kids = Vec::new();
    for child in node.children.borrow().iter() {
        walk(child, pre, in_link, in_data_table, &mut kids);
    }
    out.push(Out::Elem(OutElem {
        tag: tag.to_owned(),
        attrs,
        kids,
    }));
}

fn trim_run(mut run: Vec<Out>) -> Vec<Out> {
    while run.first().is_some_and(|n| n.is_br() || n.is_blank_text()) {
        run.remove(0);
    }
    while run.last().is_some_and(|n| n.is_br() || n.is_blank_text()) {
        run.pop();
    }
    if let Some(Out::Text(first)) = run.first_mut() {
        let trimmed = first.trim_start().to_owned();
        *first = trimmed;
    }
    if let Some(Out::Text(last)) = run.last_mut() {
        let trimmed = last.trim_end().to_owned();
        *last = trimmed;
    }
    run.retain(|n| !matches!(n, Out::Text(t) if t.is_empty()));
    run
}

fn split_inline_paragraphs(run: Vec<Out>, out: &mut Vec<Out>) {
    let mut current: Vec<Out> = Vec::new();
    let mut br_count = 0usize;
    let mut pending_blanks: Vec<Out> = Vec::new();

    for item in run {
        if item.is_br() {
            br_count += 1;
            pending_blanks.push(item);
        } else if item.is_blank_text() && br_count > 0 {
            pending_blanks.push(item);
        } else {
            if br_count >= 2 {
                let piece = trim_run(std::mem::take(&mut current));
                if piece.iter().any(Out::has_content) {
                    out.push(Out::Elem(OutElem {
                        tag: "p".to_owned(),
                        attrs: Vec::new(),
                        kids: piece,
                    }));
                }
                pending_blanks.clear();
            } else {
                current.append(&mut pending_blanks);
            }
            br_count = 0;
            current.push(item);
        }
    }

    let piece = trim_run(current);
    if piece.iter().any(Out::has_content) {
        out.push(Out::Elem(OutElem {
            tag: "p".to_owned(),
            attrs: Vec::new(),
            kids: piece,
        }));
    }
}

fn paragraphs(kids: Vec<Out>, keep_lone: bool) -> Vec<Out> {
    if keep_lone && !kids.iter().any(Out::is_block) {
        return trim_run(kids);
    }

    let mut out = Vec::new();
    let mut inline_run = Vec::new();
    for item in kids {
        if item.is_block() {
            if !inline_run.is_empty() {
                split_inline_paragraphs(std::mem::take(&mut inline_run), &mut out);
            }
            out.push(item);
        } else {
            inline_run.push(item);
        }
    }
    if !inline_run.is_empty() {
        split_inline_paragraphs(inline_run, &mut out);
    }
    out
}

fn flatten_blocks(kids: Vec<Out>) -> Vec<Out> {
    let mut out: Vec<Out> = Vec::new();
    for item in kids {
        match item {
            Out::Elem(e) if e.is_block() => {
                if e.tag == "hr" {
                    continue;
                }
                if out.iter().any(Out::has_content) {
                    out.push(Out::Elem(OutElem {
                        tag: "br".to_owned(),
                        attrs: Vec::new(),
                        kids: Vec::new(),
                    }));
                }
                out.extend(flatten_blocks(e.kids));
            }
            other => out.push(other),
        }
    }
    out
}

fn wrap_inline(shell: &OutElem, kids: Vec<Out>) -> Vec<Out> {
    let mut out = Vec::new();
    let mut inline_buf = Vec::new();

    let flush = |buf: &mut Vec<Out>, out: &mut Vec<Out>| {
        if buf.iter().any(Out::has_content) {
            let mut copy = shell.empty_shell();
            copy.kids = std::mem::take(buf);
            out.push(Out::Elem(copy));
        } else {
            buf.clear();
        }
    };

    for item in kids {
        match item {
            Out::Elem(mut block) if block.is_block() => {
                flush(&mut inline_buf, &mut out);
                if block.tag == "hr" {
                    out.push(Out::Elem(block));
                } else {
                    let mut inner = shell.empty_shell();
                    inner.kids = std::mem::take(&mut block.kids);
                    block.kids = vec![Out::Elem(inner)];
                    out.push(Out::Elem(block));
                }
            }
            other => inline_buf.push(other),
        }
    }
    flush(&mut inline_buf, &mut out);
    out
}

fn merge_adjacent_text(nodes: Vec<Out>) -> Vec<Out> {
    let mut merged: Vec<Out> = Vec::with_capacity(nodes.len());
    for node in nodes {
        match (merged.last_mut(), node) {
            (Some(Out::Text(prev)), Out::Text(next)) => prev.push_str(&next),
            (_, other) => merged.push(other),
        }
    }
    merged
}

fn tidy(nodes: Vec<Out>, root: bool) -> Vec<Out> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Out::Text(t) => out.push(Out::Text(t)),
            Out::Elem(mut e) => {
                if matches!(e.tag.as_str(), "br" | "hr" | "img") {
                    out.push(Out::Elem(e));
                    continue;
                }
                if e.keeps_space() {
                    if e.has_content() {
                        out.push(Out::Elem(e));
                    }
                    continue;
                }

                e.kids = tidy(e.kids, false);

                if matches!(
                    e.tag.as_str(),
                    "div" | "blockquote" | "li" | "td" | "th" | "dd" | "figure"
                ) {
                    let keep_lone = e.tag != "div";
                    e.kids = paragraphs(e.kids, keep_lone);
                }

                if matches!(
                    e.tag.as_str(),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p"
                ) && e.kids.iter().any(Out::is_block)
                {
                    e.kids = trim_run(flatten_blocks(e.kids));
                }

                if !e.has_content() {
                    continue;
                }

                if e.tag == "div" && e.attrs.is_empty() {
                    out.extend(e.kids);
                } else if !e.is_block() && e.kids.iter().any(Out::is_block) {
                    let shell = e.empty_shell();
                    out.extend(wrap_inline(&shell, e.kids));
                } else {
                    out.push(Out::Elem(e));
                }
            }
        }
    }

    let merged = merge_adjacent_text(out);
    if root {
        paragraphs(merged, false)
    } else {
        merged
    }
}

/// Extract cleaned top-level Reader View HTML blocks from a message body.
pub fn extract_blocks(body: &str) -> Vec<String> {
    if !body.contains('<') {
        let escaped = escape(body.trim_matches('\n'));
        return vec![format!("<div class=\"buzon-plain\">{escaped}</div>")];
    }

    let dom = html5ever::parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut body.as_bytes())
        .unwrap_or_default();

    let mut walked = Vec::new();
    walk(&dom.document, false, false, false, &mut walked);
    let cleaned = tidy(walked, true);

    cleaned
        .into_iter()
        .map(|node| {
            let mut buf = String::new();
            node.write(&mut buf);
            buf
        })
        .collect()
}

/// Extract cleaned Reader View inner HTML from a message body.
pub fn extract(body: &str) -> String {
    extract_blocks(body).concat()
}

/// Render a standalone Reader View HTML document styled for light or dark theme with `accent`.
pub fn render(body: &str, dark: bool, accent: &str) -> String {
    let (scheme, fg, muted) = if dark {
        ("dark", "#e6e6e6", "#b0b0b0")
    } else {
        ("light", "#1a1a1a", "#5c5c5c")
    };
    const RULE: &str = "rgba(128,128,128,0.35)";
    const SOFT: &str = "rgba(128,128,128,0.12)";

    let css = format!(
        ":root{{color-scheme:{scheme};}}\
html{{margin:0;padding:0;background:transparent;}}\
body{{color:{fg};font:15px/1.6 system-ui,\"Adwaita Sans\",Cantarell,sans-serif;overflow-wrap:anywhere;-webkit-font-smoothing:antialiased;background:transparent;max-width:44em;margin:0 auto;padding:22px 26px 26px;box-sizing:border-box;}}\
p,ul,ol,dl,blockquote,pre,table,figure,.buzon-plain{{margin:0 0 1em;}}\
body>:last-child{{margin-bottom:0;}}\
h1,h2,h3,h4,h5,h6{{margin:1.4em 0 0.5em;line-height:1.25;font-weight:700;}}\
h1{{font-size:1.5em;}}h2{{font-size:1.3em;}}h3{{font-size:1.15em;}}h4,h5,h6{{font-size:1em;}}\
body>:first-child{{margin-top:0;}}\
a{{color:{accent};text-decoration:none;}}a:hover{{text-decoration:underline;}}\
img{{display:block;max-width:100%;height:auto;margin:1em auto;border-radius:8px;}}\
a img{{margin:0.5em 0;}}\
blockquote{{padding-block:0.1em;padding-inline:1em 0;border-inline-start:3px solid {RULE};color:{muted};}}\
blockquote blockquote{{margin:0.5em 0;}}\
pre,code,kbd,samp{{font-family:ui-monospace,\"Adwaita Mono\",monospace;font-size:0.9em;}}\
pre{{background:{SOFT};padding:12px 14px;border-radius:8px;overflow-x:auto;white-space:pre-wrap;}}\
code,kbd,samp{{background:{SOFT};padding:0.1em 0.3em;border-radius:4px;}}\
pre code{{background:none;padding:0;}}\
hr{{border:0;border-top:1px solid {RULE};margin:1.6em 0;}}\
ul,ol{{padding-inline-start:1.5em;}}li{{margin:0.25em 0;}}\
dt{{font-weight:700;}}dd{{margin:0 0 0.5em;margin-inline-start:1.5em;}}\
table{{border-collapse:collapse;max-width:100%;font-size:0.95em;display:block;overflow-x:auto;}}\
th,td{{padding:6px 10px;border-bottom:1px solid {RULE};text-align:start;vertical-align:top;}}\
th{{font-weight:700;}}\
figcaption,small{{font-size:0.85em;color:{muted};}}\
.buzon-plain{{white-space:pre-wrap;}}\
mark{{background:rgba(229,165,10,0.35);color:inherit;}}\
p,li,dt,dd,h1,h2,h3,h4,h5,h6,th,td,figcaption,div,pre{{unicode-bidi:plaintext;}}"
    );

    let content = extract(body);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>{css}</style></head><body>{content}</body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_plain_text_and_strips_hidden_tracking_pixels_and_unsafe_links() {
        assert_eq!(
            extract("Hello\nworld"),
            "<div class=\"buzon-plain\">Hello\nworld</div>"
        );

        let html = concat!(
            "<div style=\"display:none\">Preheader</div>",
            "<div style=\"overflow:hidden;max-height:0px\">Also hidden</div>",
            "<img src=\"https://track.example/pixel.gif\" width=\"1\" height=\"1\">",
            "<p><a href=\"javascript:alert(1)\">Bad</a> and <a href=\"https://ok.example\">Good</a></p>",
        );
        let out = extract(html);
        assert!(!out.contains("Preheader"));
        assert!(!out.contains("Also hidden"));
        assert!(!out.contains("pixel.gif"));
        assert!(!out.contains("javascript:"));
        assert!(out.contains("Bad and <a href=\"https://ok.example\">Good</a>"));
    }

    #[test]
    fn distinguishes_layout_tables_from_data_tables_and_renders_document() {
        let layout = "<table><tr><td><p>Column A</p></td><td><p>Column B</p></td></tr></table>";
        let layout_out = extract(layout);
        assert!(!layout_out.contains("<table"));
        assert!(layout_out.contains("<p>Column A</p>"));

        let data =
            "<table><tr><th>Item</th><th>Qty</th></tr><tr><td>Apples</td><td>3</td></tr></table>";
        let data_out = extract(data);
        assert!(data_out.contains("<table>"));
        assert!(data_out.contains("<th>Item</th>"));

        let doc = render(data, true, "#3584e4");
        assert!(doc.starts_with("<!doctype html>"));
        assert!(doc.contains("color-scheme:dark;"));
        assert!(doc.contains("color:#3584e4;"));
    }
}
