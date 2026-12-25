// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Daniel Miguel Tejedor

//! Marks which parts of an outgoing HTML body are written right to left.
//!
//! A message with no right-to-left letter in it is left exactly as it is. Otherwise every block gets
//! a `dir` attribute where its direction differs from what surrounds it, decided by its first strong
//! character, and lines of one block that run the other way get a wrapper of their own. A direction
//! the author already declared is never overridden.
//!
//! In a reply or a forward, the `blockquote` that follows the attribution (`buzon-quote-attr`) is
//! somebody else's mail: it can be marked as a whole, but nothing inside it is touched.
//!
//! The quoted mail is hostile input, so nothing here recurses over the document.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use html5ever::serialize::{serialize, SerializeOpts, TraversalScope};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{local_name, ns, parse_document, Attribute, LocalName, QualName};
use markup5ever_rcdom::{Handle, Node, NodeData, RcDom, SerializableHandle};

/// The class of the line Buzón writes above the mail it quotes.
const ATTRIBUTION_CLASS: &str = "buzon-quote-attr";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dir {
    Ltr,
    Rtl,
}

impl Dir {
    fn attribute(self) -> &'static str {
        match self {
            Dir::Ltr => "ltr",
            Dir::Rtl => "rtl",
        }
    }
}

/// What an element does to the text around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A block of lines: a line that runs the other way gets a `div`.
    Block,
    /// A block that may only hold inline content: its lines get a `span`.
    Paragraph,
    /// A list, table or quotation: one direction for all it holds.
    Container,
    /// Ends a line and is never marked.
    Boundary,
    /// Part of the line it stands in.
    Inline,
}

fn kind(name: &str) -> Kind {
    match name {
        "address" | "article" | "aside" | "caption" | "center" | "dd" | "details" | "div"
        | "dt" | "figcaption" | "figure" | "footer" | "header" | "li" | "main" | "nav"
        | "section" | "td" | "th" => Kind::Block,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "pre" | "summary" => Kind::Paragraph,
        "blockquote" | "dl" | "menu" | "ol" | "table" | "ul" => Kind::Container,
        "br" | "hr" | "fieldset" | "form" => Kind::Boundary,
        _ => Kind::Inline,
    }
}

/// Elements whose text is not prose of the message.
fn is_unread(name: &str) -> bool {
    matches!(
        name,
        "bdi" | "math" | "script" | "style" | "svg" | "template" | "textarea"
    )
}

/// The direction a character gives to the text it starts, if it gives one.
fn strong(c: char) -> Option<Dir> {
    match c {
        '\u{200E}' => Some(Dir::Ltr),
        '\u{200F}' | '\u{061C}' => Some(Dir::Rtl),
        c if !c.is_alphabetic() => None,
        // The blocks Unicode keeps for right-to-left scripts.
        '\u{0590}'..='\u{08FF}'
        | '\u{FB1D}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFF}'
        | '\u{10800}'..='\u{10FFF}'
        | '\u{1E800}'..='\u{1EFFF}' => Some(Dir::Rtl),
        _ => Some(Dir::Ltr),
    }
}

fn element_name(node: &Node) -> Option<&str> {
    match &node.data {
        NodeData::Element { name, .. } => Some(&name.local),
        _ => None,
    }
}

fn attribute(node: &Node, wanted: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    attrs
        .borrow()
        .iter()
        .find(|a| &*a.name.local == wanted)
        .map(|a| a.value.to_string())
}

/// The first strong direction inside an element.
#[derive(Clone, Copy, Default)]
struct Found {
    /// Anywhere in it.
    all: Option<Dir>,
    /// In its own lines, leaving out the blocks nested in it.
    own: Option<Dir>,
}

struct Document {
    found: HashMap<*const Node, Found>,
    quoted: HashSet<*const Node>,
}

impl Document {
    /// Reads every element once, children before parents.
    fn read(&mut self, root: &Handle) {
        let mut stack = vec![(root.clone(), false)];
        while let Some((node, children_done)) = stack.pop() {
            if children_done {
                let children = node.children.borrow();
                let found = Found {
                    all: children.iter().find_map(|child| self.all(child)),
                    own: children.iter().find_map(|child| self.own(child)),
                };
                self.found.insert(Rc::as_ptr(&node), found);
                continue;
            }
            stack.push((node.clone(), true));
            for child in node.children.borrow().iter() {
                if element_name(child).is_some_and(|name| !is_unread(name)) {
                    stack.push((child.clone(), false));
                }
            }
        }
    }

    fn found(&self, node: &Handle) -> Found {
        self.found
            .get(&Rc::as_ptr(node))
            .copied()
            .unwrap_or_default()
    }

    /// What `node` contributes to the direction of an element holding it.
    fn all(&self, node: &Handle) -> Option<Dir> {
        match &node.data {
            NodeData::Text { contents } => contents.borrow().chars().find_map(strong),
            NodeData::Element { .. } if !self.is_set_apart(node) => self.found(node).all,
            _ => None,
        }
    }

    /// What `node` contributes to the direction of the line it stands in.
    fn own(&self, node: &Handle) -> Option<Dir> {
        match &node.data {
            NodeData::Text { contents } => contents.borrow().chars().find_map(strong),
            NodeData::Element { name, .. }
                if !self.is_set_apart(node) && kind(&name.local) == Kind::Inline =>
            {
                self.found(node).own
            }
            _ => None,
        }
    }

    /// Whether an element's text says nothing about the elements around it.
    fn is_set_apart(&self, node: &Handle) -> bool {
        attribute(node, "dir").is_some()
            || self.quoted.contains(&Rc::as_ptr(node))
            || element_name(node).is_some_and(is_unread)
    }

    /// Whether the author's own text has any right-to-left character.
    fn has_rtl(&self, body: &Handle) -> bool {
        let mut stack = vec![body.clone()];
        while let Some(node) = stack.pop() {
            match &node.data {
                NodeData::Text { contents }
                    if contents
                        .borrow()
                        .chars()
                        .any(|c| strong(c) == Some(Dir::Rtl)) =>
                {
                    return true;
                }
                NodeData::Element { name, .. }
                    if !is_unread(&name.local) && !self.quoted.contains(&Rc::as_ptr(&node)) =>
                {
                    stack.extend(node.children.borrow().iter().cloned());
                }
                _ => {}
            }
        }
        false
    }

    /// Marks everything below `body`, whose direction is `message`.
    fn mark(&self, body: &Handle, message: Dir) {
        let mut stack = Vec::new();
        self.split_lines(body, message, Kind::Block, &mut stack);
        while let Some((node, inherited)) = stack.pop() {
            let Some(name) = element_name(&node) else {
                continue;
            };
            if is_unread(name) {
                continue;
            }
            let kind = kind(name);
            let found = self.found(&node);
            let quoted = self.quoted.contains(&Rc::as_ptr(&node));

            if let Some(declared) = attribute(&node, "dir") {
                let inside = match declared.trim().to_ascii_lowercase().as_str() {
                    "rtl" => Dir::Rtl,
                    "ltr" => Dir::Ltr,
                    "auto" => found.all.unwrap_or(inherited),
                    _ => inherited,
                };
                if !quoted {
                    push_children(&node, inside, &mut stack);
                }
                continue;
            }

            let direction = match kind {
                Kind::Block | Kind::Paragraph => found.own,
                Kind::Container => found.all,
                Kind::Boundary | Kind::Inline => None,
            }
            .unwrap_or(inherited);
            if direction != inherited {
                add_attribute(&node, local_name!("dir"), direction.attribute());
            }

            if quoted {
                continue;
            }
            match kind {
                Kind::Block | Kind::Paragraph => {
                    self.split_lines(&node, direction, kind, &mut stack);
                }
                _ => push_children(&node, direction, &mut stack),
            }
        }
    }

    /// Gives each line of `parent` a wrapper of its own, if any of them runs against `direction`.
    /// Queues the children with the direction each of them ends up inside.
    fn split_lines(
        &self,
        parent: &Handle,
        direction: Dir,
        kind_of_parent: Kind,
        stack: &mut Vec<(Handle, Dir)>,
    ) {
        let ends_line =
            |node: &Handle| element_name(node).is_some_and(|name| kind(name) != Kind::Inline);
        let line_direction = |line: &[Handle]| line.iter().find_map(|node| self.own(node));

        let mixed = parent
            .children
            .borrow()
            .split(ends_line)
            .any(|line| line_direction(line).is_some_and(|d| d != direction));
        if !mixed {
            push_children(parent, direction, stack);
            return;
        }

        let children = parent.children.take();
        let mut rebuilt = Vec::new();
        let mut line: Vec<Handle> = Vec::new();
        // The end of the parent closes the last line, like any other boundary.
        for node in children.into_iter().map(Some).chain([None]) {
            if let Some(node) = node.as_ref().filter(|node| !ends_line(node)) {
                line.push(node.clone());
                continue;
            }
            let is_break = node.as_ref().and_then(|n| element_name(n)) == Some("br");
            let blank = line.iter().all(is_blank);
            if is_break || !blank {
                let found = line_direction(&line);
                let inside = found.unwrap_or(direction);
                let content = if blank {
                    line.clear();
                    vec![element(local_name!("br"), Vec::new())]
                } else {
                    stack.extend(line.iter().map(|node| (node.clone(), inside)));
                    std::mem::take(&mut line)
                };
                rebuilt.push(wrapper(
                    kind_of_parent,
                    (inside != direction).then_some(inside),
                    content,
                ));
            }
            line.clear();
            if let Some(boundary) = node {
                // The wrapper now does the work of a line break.
                if !is_break {
                    stack.push((boundary.clone(), direction));
                    rebuilt.push(boundary);
                }
            }
        }
        parent.children.replace(rebuilt);
    }
}

fn push_children(node: &Handle, direction: Dir, stack: &mut Vec<(Handle, Dir)>) {
    stack.extend(
        node.children
            .borrow()
            .iter()
            .map(|child| (child.clone(), direction)),
    );
}

/// Whether a node shows nothing: white space or a comment.
fn is_blank(node: &Handle) -> bool {
    match &node.data {
        NodeData::Text { contents } => contents.borrow().trim().is_empty(),
        NodeData::Element { .. } => false,
        _ => true,
    }
}

fn new_attribute(name: LocalName, value: &str) -> Attribute {
    Attribute {
        name: QualName::new(None, ns!(), name),
        value: StrTendril::from(value),
    }
}

fn add_attribute(node: &Handle, name: LocalName, value: &str) {
    if let NodeData::Element { attrs, .. } = &node.data {
        attrs.borrow_mut().push(new_attribute(name, value));
    }
}

fn element(name: LocalName, attrs: Vec<Attribute>) -> Handle {
    Node::new(NodeData::Element {
        name: QualName::new(None, ns!(html), name),
        attrs: RefCell::new(attrs),
        template_contents: RefCell::new(None),
        mathml_annotation_xml_integration_point: false,
    })
}

fn wrapper(parent: Kind, direction: Option<Dir>, content: Vec<Handle>) -> Handle {
    let mut attrs = Vec::new();
    let name = if parent == Kind::Paragraph {
        attrs.push(new_attribute(local_name!("style"), "display:block"));
        local_name!("span")
    } else {
        local_name!("div")
    };
    if let Some(direction) = direction {
        attrs.push(new_attribute(local_name!("dir"), direction.attribute()));
    }
    let wrapper = element(name, attrs);
    wrapper.children.replace(content);
    wrapper
}

fn child_named(parent: &Handle, name: &str) -> Option<Handle> {
    parent
        .children
        .borrow()
        .iter()
        .find(|child| element_name(child) == Some(name))
        .cloned()
}

/// The quotations that follow an attribution line, at the top level of the message.
fn quoted_mail(body: &Handle) -> HashSet<*const Node> {
    let mut quoted = HashSet::new();
    let mut after_attribution = false;
    for child in body.children.borrow().iter() {
        let Some(name) = element_name(child) else {
            continue;
        };
        if after_attribution && name == "blockquote" {
            quoted.insert(Rc::as_ptr(child));
        }
        after_attribution = attribute(child, "class").is_some_and(|classes| {
            classes
                .split_ascii_whitespace()
                .any(|class| class == ATTRIBUTION_CLASS)
        });
    }
    quoted
}

/// Returns `html`, the body of a message about to be sent, with its right-to-left text marked.
pub fn stamp(html: &str) -> String {
    // Opening the body first keeps styles and comments that lead the fragment inside it.
    let dom = parse_document(RcDom::default(), Default::default()).one(format!("<body>{html}"));
    let Some(body) = child_named(&dom.document, "html").and_then(|root| child_named(&root, "body"))
    else {
        return html.to_owned();
    };

    let mut document = Document {
        found: HashMap::new(),
        quoted: quoted_mail(&body),
    };
    if !document.has_rtl(&body) {
        return html.to_owned();
    }
    document.read(&body);
    let message = document.found(&body).all.unwrap_or(Dir::Ltr);
    document.mark(&body, message);

    let mut out = Vec::new();
    let options = SerializeOpts {
        traversal_scope: TraversalScope::ChildrenOnly(None),
        ..Default::default()
    };
    if serialize(&mut out, &SerializableHandle::from(body), options).is_err() {
        return html.to_owned();
    }
    let out = String::from_utf8_lossy(&out);
    match message {
        Dir::Rtl => format!(r#"<div dir="rtl">{out}</div>"#),
        Dir::Ltr => out.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::stamp;

    #[test]
    fn a_message_without_right_to_left_text_is_left_alone() {
        for html in [
            "<p class=a>Hello<br>world</p>",
            "<p>12 + 3 = ١٥؟</p>",
            "<style>/* שלום */</style><p class=a>Hi</p>",
            "<div class=buzon-quote-attr>Ann wrote:</div><blockquote>שלום</blockquote>",
            "",
        ] {
            assert_eq!(stamp(html), html);
        }
    }

    #[test]
    fn a_right_to_left_message_is_wrapped_and_its_other_blocks_marked() {
        assert_eq!(
            stamp("<p>שלום</p><p>Hello</p>"),
            r#"<div dir="rtl"><p>שלום</p><p dir="ltr">Hello</p></div>"#
        );
        assert_eq!(
            stamp("<p>Hello</p><ul><li>שלום</li><li>Hi</li></ul>"),
            r#"<p>Hello</p><ul dir="rtl"><li>שלום</li><li dir="ltr">Hi</li></ul>"#
        );
    }

    #[test]
    fn lines_that_run_the_other_way_get_their_own_wrapper() {
        assert_eq!(
            stamp("<div>Hello<br><br>שלום<br></div>"),
            r#"<div><div>Hello</div><div><br></div><div dir="rtl">שלום</div></div>"#
        );
        assert_eq!(
            stamp("<p>Hello<br>שלום</p>"),
            r#"<p><span style="display:block">Hello</span><span style="display:block" dir="rtl">שלום</span></p>"#
        );
        assert_eq!(
            stamp("<p>שלום</p>Hello"),
            r#"<div dir="rtl"><p>שלום</p><div dir="ltr">Hello</div></div>"#
        );
    }

    #[test]
    fn a_declared_direction_is_kept() {
        assert_eq!(
            stamp(r#"<div dir="ltr">Hello<br>שלום</div>"#),
            r#"<div dir="ltr">Hello<br>שלום</div>"#
        );
        assert_eq!(
            stamp(r#"<p>Hi</p><div dir="RTL"><p>Hello</p></div><p>שלום</p>"#),
            r#"<p>Hi</p><div dir="RTL"><p dir="ltr">Hello</p></div><p dir="rtl">שלום</p>"#
        );
    }

    #[test]
    fn quoted_mail_is_marked_only_on_the_outside() {
        let html = concat!(
            r#"<p>שלום</p><div class="buzon-quote-attr">Ann wrote:</div>"#,
            r#"<blockquote><p>Hello</p><p>שלום<br>Hi</p></blockquote>"#
        );
        assert_eq!(
            stamp(html),
            concat!(
                r#"<div dir="rtl"><p>שלום</p><div class="buzon-quote-attr" dir="ltr">Ann wrote:</div>"#,
                r#"<blockquote dir="ltr"><p>Hello</p><p>שלום<br>Hi</p></blockquote></div>"#
            )
        );
    }

    #[test]
    fn very_deep_nesting_does_not_overflow_the_stack() {
        for tag in ["<div>", "<span>"] {
            let html = format!("{}שלום", tag.repeat(20_000));
            assert!(stamp(&html).starts_with(r#"<div dir="rtl">"#));
        }
    }
}
