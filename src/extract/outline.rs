//! Semantic page outline for browser-free AI models ([`Dom::outline`]).
//!
//! Extracts structural landmarks (`banner`, `main`, `navigation`, `aside`,
//! `contentinfo`, `region`, `search`, `article`, `form`, `dialog`), headings (`h1`–`h6`),
//! and interactive controls (`button`, `link`, `textbox`, `searchbox`,
//! `combobox`, `checkbox`, `radio`), with accessible names and minimal unique
//! CSS selectors.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString as _};
use alloc::vec;
use alloc::vec::Vec;

use super::{collapse, is_space};
use crate::NodeId;
use crate::serialize::walk;
use crate::tags::{self, Display};
use crate::tree::{Dom, NodeRef};

/// An element in the semantic page outline.
///
/// ```
/// let dom = domq::parse("<nav><a href='/'>Home</a></nav>");
/// let outline = dom.outline();
/// let link = &outline.nodes()[1];
/// assert_eq!((link.role.as_str(), link.name.as_deref()), ("link", Some("Home")));
/// assert_eq!(link.href.as_deref(), Some("/"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutlineNode {
    /// 1-based index reference assigned in document outline order.
    pub ref_id: usize,
    /// Semantic role (e.g. `"banner"`, `"navigation"`, `"link"`, `"button"`, `"heading"`, `"textbox"`).
    pub role: String,
    /// Accessible name, if available (e.g. from `aria-label`, `<label>`, inner text, `alt`, `title`).
    pub name: Option<String>,
    /// Heading level (1..=6) for `role == "heading"`.
    pub level: Option<u8>,
    /// Minimal, unique CSS selector that resolves back to this element.
    pub selector: String,
    /// Target URL for links (`href`), if present.
    pub href: Option<String>,
    /// HTML tag name (e.g. `"a"`, `"button"`, `"h1"`, `"input"`).
    pub tag: String,
    /// Tree depth in the outline hierarchy (starting at 0 for top-level landmarks).
    pub depth: usize,
    /// Byte range in the original HTML source, if known.
    pub source_range: Option<(usize, usize)>,
}

impl OutlineNode {
    /// Render this outline node as a JSON object string.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"ref\":");
        push_usize(&mut out, self.ref_id);
        out.push_str(",\"role\":");
        write_str(&mut out, &self.role);
        out.push_str(",\"name\":");
        match &self.name {
            Some(name) => write_str(&mut out, name),
            None => out.push_str("null"),
        }
        out.push_str(",\"level\":");
        match self.level {
            Some(lvl) => push_usize(&mut out, lvl as usize),
            None => out.push_str("null"),
        }
        out.push_str(",\"selector\":");
        write_str(&mut out, &self.selector);
        out.push_str(",\"href\":");
        match &self.href {
            Some(href) => write_str(&mut out, href),
            None => out.push_str("null"),
        }
        out.push_str(",\"tag\":");
        write_str(&mut out, &self.tag);
        out.push_str(",\"depth\":");
        push_usize(&mut out, self.depth);
        out.push_str(",\"source_range\":");
        match self.source_range {
            Some((start, end)) => {
                out.push('[');
                push_usize(&mut out, start);
                out.push(',');
                push_usize(&mut out, end);
                out.push(']');
            }
            None => out.push_str("null"),
        }
        out.push('}');
        out
    }
}

/// The semantic page outline of landmarks, headings, interactive controls, and forms.
///
/// ```
/// let dom = domq::parse("<main><h1>Title</h1><button>Send</button></main>");
/// let outline = dom.outline();
/// assert_eq!(outline.len(), 3);
/// assert!(!outline.is_empty());
/// assert_eq!(
///     outline.to_text(),
///     "[1] main\n[2]   heading 1 \"Title\"\n[3]   button \"Send\" -> main > button",
/// );
/// assert!(outline.to_json().starts_with("[{\"ref\":1,\"role\":\"main\""));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageOutline {
    /// Outline items in document order.
    pub nodes: Vec<OutlineNode>,
}

impl PageOutline {
    /// Number of items in the outline.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the outline contains no items.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Slice of outline nodes.
    pub fn nodes(&self) -> &[OutlineNode] {
        &self.nodes
    }

    /// Render as a compact indented text outline for model prompts.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for node in &self.nodes {
            if !out.is_empty() {
                out.push('\n');
            }
            // [ref]
            out.push('[');
            push_usize(&mut out, node.ref_id);
            out.push(']');

            // 2 spaces per depth level
            out.push(' ');
            for _ in 0..node.depth {
                out.push_str("  ");
            }

            let is_control = matches!(
                node.role.as_str(),
                "button"
                    | "link"
                    | "textbox"
                    | "searchbox"
                    | "checkbox"
                    | "radio"
                    | "combobox"
                    | "spinbutton"
                    | "slider"
                    | "switch"
            );

            if let Some(level) = node.level {
                out.push_str("heading ");
                push_usize(&mut out, level as usize);
                if let Some(name) = &node.name {
                    out.push_str(" \"");
                    out.push_str(name);
                    out.push('"');
                }
            } else if is_control {
                out.push_str(&node.role);
                if let Some(name) = &node.name {
                    out.push_str(" \"");
                    out.push_str(name);
                    out.push('"');
                }
                out.push_str(" -> ");
                out.push_str(&node.selector);
            } else {
                // Landmark / form / container
                out.push_str(&node.role);
                if node.selector.starts_with('#') {
                    out.push_str(&node.selector);
                }
                if let Some(name) = &node.name {
                    out.push_str(" \"");
                    out.push_str(name);
                    out.push('"');
                }
            }
        }
        out
    }

    /// Render as a JSON array string.
    pub fn to_json(&self) -> String {
        let mut out = String::from("[");
        for (i, node) in self.nodes.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&node.to_json());
        }
        out.push(']');
        out
    }
}

impl core::fmt::Display for PageOutline {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.to_text())
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for OutlineNode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = s.serialize_struct("OutlineNode", 9)?;
        st.serialize_field("ref", &self.ref_id)?;
        st.serialize_field("role", &self.role)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("level", &self.level)?;
        st.serialize_field("selector", &self.selector)?;
        st.serialize_field("href", &self.href)?;
        st.serialize_field("tag", &self.tag)?;
        st.serialize_field("depth", &self.depth)?;
        st.serialize_field("source_range", &self.source_range)?;
        st.end()
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for PageOutline {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.nodes.serialize(s)
    }
}

impl Dom {
    /// Generate a semantic page outline of landmarks, headings, controls, and forms.
    ///
    /// This implements a static subset of HTML-AAM and accessible name computation.
    /// Only named `<section>`s become regions. Headers and footers inside an
    /// article, aside, main, nav or section are skipped, keeping their children.
    /// `<search>` is a landmark. The first supported ARIA role token wins.
    /// ARIA labels and associated labels take precedence over button labels
    /// (`alt` for image inputs, `value` for button, submit and reset inputs).
    /// A text field's current value never supplies its name.
    ///
    /// ```
    /// let dom = domq::parse(r#"
    ///   <header><nav><a href="/">Home</a></nav></header>
    ///   <main>
    ///     <h1>Welcome</h1>
    ///     <form id="search"><input type="search" name="q"><button>Go</button></form>
    ///   </main>
    /// "#);
    /// let outline = dom.outline();
    /// assert_eq!(
    ///     outline.to_text(),
    ///     "[1] banner\n\
    ///      [2]   navigation\n\
    ///      [3]     link \"Home\" -> header > nav > a\n\
    ///      [4] main\n\
    ///      [5]   heading 1 \"Welcome\"\n\
    ///      [6]   form#search\n\
    ///      [7]     searchbox -> input[name=\"q\"]\n\
    ///      [8]     button \"Go\" -> #search > button"
    /// );
    /// ```
    pub fn outline(&self) -> PageOutline {
        let mut nodes = Vec::new();
        let mut container_stack: Vec<NodeId> = Vec::new();
        let mut cx = Cx::new(self);

        for root in self.roots() {
            extract_outline_tree(root, &mut cx, &mut nodes, &mut container_stack);
        }

        PageOutline { nodes }
    }
}

impl<'a> NodeRef<'a> {
    /// Generate a semantic outline for this node and its subtree.
    pub fn outline(&self) -> PageOutline {
        let mut nodes = Vec::new();
        let mut container_stack: Vec<NodeId> = Vec::new();
        let mut cx = Cx::new(self.dom());

        extract_outline_tree(*self, &mut cx, &mut nodes, &mut container_stack);

        PageOutline { nodes }
    }
}

/// Longest accessible name, in characters; longer ones are cut and end in `…`.
pub(super) const MAX_NAME_LEN: usize = 100;

/// Something an element can be looked up by, to tell whether it is the only
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Id(&'a str),
    /// An attribute that names an element for tests: its name and value.
    Attr(&'a str, &'a str),
    /// A tag with an exact `name` attribute value.
    TagName(&'a str, &'a str),
    /// A tag (`input` / `button`) with a canonicalized `type` (`search` / `submit` / `reset`).
    TagType(&'a str, &'static str),
    Class(&'a str),
    TagClass(&'a str, &'a str),
    /// Any element of this tag name across the entire document.
    Tag(&'a str),
}

/// What the outline asks of the whole document, answered from one pass over it
/// so that no outline node has to scan the document (or its siblings, or its
/// ancestors) again (#90).
struct Cx<'a> {
    dom: &'a Dom,
    /// How many elements match each key, and the first one in document order.
    counts: BTreeMap<Key<'a>, (usize, NodeId)>,
    /// How many distinct parent element lists (plus root) contain at least one
    /// element of each tag name.
    parent_groups: BTreeMap<&'a str, usize>,
    /// The `<label>`s with a `for` attribute, by its value, in document order.
    labels_for: BTreeMap<&'a str, Vec<NodeId>>,
    /// Per node (by arena index): its position among the siblings of its tag,
    /// from 1, and how many there are. `(1, 0)` for a non-element node.
    siblings: Vec<(u32, u32)>,
    /// Names already worked out: the head of an element's text, by node, and
    /// the name a `for` value gives, so that many controls pointing at one
    /// label or one big element read it once.
    texts: BTreeMap<usize, String>,
    label_names: BTreeMap<&'a str, Option<String>>,
    /// Open elements of the walk, kept as it goes: how many are sectioning
    /// content (plus those above where it started), and the `<label>`s.
    sectioning: usize,
    open_labels: Vec<NodeId>,
}

impl<'a> Cx<'a> {
    fn new(dom: &'a Dom) -> Self {
        let mut cx = Cx {
            dom,
            counts: BTreeMap::new(),
            parent_groups: BTreeMap::new(),
            labels_for: BTreeMap::new(),
            siblings: vec![(1, 0); dom.nodes.len()],
            texts: BTreeMap::new(),
            label_names: BTreeMap::new(),
            sectioning: 0,
            open_labels: Vec::new(),
        };
        let mut classes: Vec<&str> = Vec::new();
        let mut tags: BTreeMap<&str, u32> = BTreeMap::new();
        let mut sib_buf: Vec<(usize, &str)> = Vec::new();
        index_siblings(
            dom.roots(),
            &mut cx.siblings,
            &mut cx.parent_groups,
            &mut tags,
            &mut sib_buf,
        );
        for node in dom.nodes() {
            index_siblings(
                node.child_elements(),
                &mut cx.siblings,
                &mut cx.parent_groups,
                &mut tags,
                &mut sib_buf,
            );

            let Some(tag) = node.tag_name() else {
                continue;
            };
            cx.count(Key::Tag(tag), node);
            if let Some(id) = node.attr("id") {
                cx.count(Key::Id(id), node);
            }
            for name in ["data-testid", "data-test-id"] {
                if let Some(v) = node.attr(name) {
                    cx.count(Key::Attr(name, v), node);
                }
            }
            if let Some(v) = node.attr("name") {
                cx.count(Key::TagName(tag, v), node);
            }
            if matches!(tag, "input" | "button")
                && let Some(v) = node.attr("type")
                && let Some(canon) = canonical_button_or_search_type(v)
            {
                cx.count(Key::TagType(tag, canon), node);
            }
            // An element counts once for a class it names twice.
            classes.clear();
            classes.extend(node.classes());
            classes.sort_unstable();
            classes.dedup();
            for &c in &classes {
                cx.count(Key::Class(c), node);
                cx.count(Key::TagClass(tag, c), node);
            }
            if tag.eq_ignore_ascii_case("label")
                && let Some(target) = node.attr("for")
            {
                cx.labels_for.entry(target).or_default().push(node.id());
            }
        }
        cx
    }

    fn count(&mut self, key: Key<'a>, node: NodeRef<'a>) {
        self.counts.entry(key).or_insert((0, node.id())).0 += 1;
    }

    /// Whether exactly one element has `key`.
    fn unique(&self, key: Key<'_>) -> bool {
        self.counts.get(&key).is_some_and(|&(n, _)| n == 1)
    }

    /// Whether all elements of `tag` share one parent element list (or root).
    fn unique_parent_group(&self, tag: &str) -> bool {
        self.parent_groups.get(tag) == Some(&1)
    }

    /// The text of `node` as far as a name can use it: collapsed, and cut at
    /// one character more than the longest name, so that cutting it to a name
    /// gives what the whole text would.
    fn text_head(&mut self, node: NodeRef<'a>) -> String {
        if let Some(text) = self.texts.get(&node.id().index()) {
            return text.clone();
        }
        let text = head_text(node);
        self.texts.insert(node.id().index(), text.clone());
        text
    }

    /// The name the first `<label for=id>` with text gives.
    fn label_for(&mut self, id: &'a str) -> Option<String> {
        if let Some(name) = self.label_names.get(id) {
            return name.clone();
        }
        let labels = self.labels_for.get(id).cloned().unwrap_or_default();
        let mut name = None;
        for label in labels {
            let Some(label) = self.dom.get(label) else {
                continue;
            };
            let text = self.text_head(label);
            if !text.is_empty() {
                name = Some(truncate_name(text));
                break;
            }
        }
        self.label_names.insert(id, name.clone());
        name
    }
}

/// `collapse(node.to_text())`, cut after `MAX_NAME_LEN + 1` characters.
pub(super) fn head_text(node: NodeRef<'_>) -> String {
    let mut text = collapse(&node.text_head(MAX_NAME_LEN + 1));
    if let Some((cut, _)) = text.char_indices().nth(MAX_NAME_LEN + 1) {
        text.truncate(cut);
    }
    text
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElementRole {
    Landmark(&'static str),
    Section,
    Heading(u8),
    Control(&'static str),
    Form,
    None,
}

/// `sectioned`: the element is inside `article`, `aside`, `main`, `nav` or
/// `section`, which makes a `header` or `footer` a plain one, not a landmark.
fn classify_element(node: NodeRef<'_>, sectioned: bool) -> ElementRole {
    const LANDMARKS: &[&str] = &[
        "banner",
        "navigation",
        "main",
        "complementary",
        "contentinfo",
        "region",
        "article",
        "dialog",
        "search",
        "feed",
    ];
    const CONTROLS: &[&str] = &[
        "button",
        "link",
        "checkbox",
        "radio",
        "textbox",
        "searchbox",
        "combobox",
        "spinbutton",
        "slider",
        "switch",
        "tab",
        "tabpanel",
        "menuitem",
    ];
    // Keep the canonical spelling without allocating a lowercase copy of each token.
    for token in node.attr("role").unwrap_or("").split_ascii_whitespace() {
        if let Some(&role) = LANDMARKS.iter().find(|r| token.eq_ignore_ascii_case(r)) {
            return ElementRole::Landmark(role);
        }
        if let Some(&role) = CONTROLS.iter().find(|r| token.eq_ignore_ascii_case(r)) {
            return ElementRole::Control(role);
        }
        if token.eq_ignore_ascii_case("form") {
            return ElementRole::Form;
        }
        if token.eq_ignore_ascii_case("heading") {
            let level = node
                .attr("aria-level")
                .and_then(|l| l.trim().parse::<u8>().ok())
                .filter(|&l| (1..=6).contains(&l))
                .unwrap_or(2);
            return ElementRole::Heading(level);
        }
        if ["none", "presentation", "generic"]
            .iter()
            .any(|r| token.eq_ignore_ascii_case(r))
        {
            return ElementRole::None;
        }
    }

    let tag = node.tag_name().unwrap_or("");
    match tag {
        "header" if !sectioned => ElementRole::Landmark("banner"),
        "footer" if !sectioned => ElementRole::Landmark("contentinfo"),
        "main" => ElementRole::Landmark("main"),
        "nav" => ElementRole::Landmark("navigation"),
        "aside" => ElementRole::Landmark("complementary"),
        "article" => ElementRole::Landmark("article"),
        "section" => ElementRole::Section,
        "search" => ElementRole::Landmark("search"),
        "dialog" => ElementRole::Landmark("dialog"),
        "form" => ElementRole::Form,
        "h1" => ElementRole::Heading(1),
        "h2" => ElementRole::Heading(2),
        "h3" => ElementRole::Heading(3),
        "h4" => ElementRole::Heading(4),
        "h5" => ElementRole::Heading(5),
        "h6" => ElementRole::Heading(6),
        "button" => ElementRole::Control("button"),
        "summary" => ElementRole::Control("button"),
        "select" => ElementRole::Control("combobox"),
        "textarea" => ElementRole::Control("textbox"),
        "a" | "area" => {
            if node.has_attr("href") {
                ElementRole::Control("link")
            } else {
                ElementRole::None
            }
        }
        "input" => {
            let input_type = node.attr("type").map(str::trim).unwrap_or("text");
            let input_type_lower = input_type.to_ascii_lowercase();
            match input_type_lower.as_str() {
                "hidden" => ElementRole::None,
                "button" | "submit" | "reset" | "image" => ElementRole::Control("button"),
                "checkbox" => ElementRole::Control("checkbox"),
                "radio" => ElementRole::Control("radio"),
                "search" => ElementRole::Control("searchbox"),
                "number" => ElementRole::Control("spinbutton"),
                "range" => ElementRole::Control("slider"),
                _ => ElementRole::Control("textbox"),
            }
        }
        _ => ElementRole::None,
    }
}

fn in_sectioning_content(node: NodeRef<'_>) -> bool {
    node.ancestors().any(|p| is_sectioning(p.tag_name()))
}

fn is_sectioning(tag: Option<&str>) -> bool {
    matches!(tag, Some("article" | "aside" | "main" | "nav" | "section"))
}

fn named_role<'a>(
    node: NodeRef<'a>,
    cx: &mut Cx<'a>,
) -> Option<(ElementRole, &'static str, Option<String>)> {
    let role = classify_element(node, cx.sectioning > 0);
    let label = match role {
        ElementRole::Landmark(r) | ElementRole::Control(r) => r,
        ElementRole::Section => "region",
        ElementRole::Heading(_) => "heading",
        ElementRole::Form => "form",
        ElementRole::None => return None,
    };
    let name = compute_accessible_name(node, cx, label);
    if role == ElementRole::Section && name.is_none() {
        return None;
    }
    Some((role, label, name))
}

fn is_hidden_element(node: NodeRef<'_>) -> bool {
    let tag = node.tag_name().unwrap_or("");
    (tags::display(tag) == Display::Hidden
        && !(tag == "noscript" && node.dom().noscript_is_content()))
        || node.hides_itself()
        || node
            .attr("aria-hidden")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

fn extract_outline_tree<'a>(
    root: NodeRef<'a>,
    cx: &mut Cx<'a>,
    nodes: &mut Vec<OutlineNode>,
    container_stack: &mut Vec<NodeId>,
) {
    // What is open above `root` counts too.
    cx.sectioning = usize::from(in_sectioning_content(root));
    cx.open_labels.clear();
    cx.open_labels.extend(
        root.ancestors()
            .find(|p| p.tag_name() == Some("label"))
            .map(|p| p.id()),
    );

    walk(root, |node, enter| {
        if !node.is_element() {
            return false;
        }

        if is_hidden_element(node) {
            return false;
        }

        let tag = node.tag_name();

        if enter {
            if let Some((role, role_str, name)) = named_role(node, cx) {
                let depth = container_stack.len();
                let ref_id = nodes.len() + 1;
                let level = match role {
                    ElementRole::Heading(lvl) => Some(lvl),
                    _ => None,
                };

                let selector = synthesize_selector(node, cx);
                let href = if matches!(role, ElementRole::Control("link")) {
                    node.attr("href").map(String::from)
                } else {
                    None
                };
                let tag = tag.unwrap_or("").to_string();
                let source_range = node.source_range().map(|r| (r.start, r.end));

                nodes.push(OutlineNode {
                    ref_id,
                    role: role_str.to_string(),
                    name,
                    level,
                    selector,
                    href,
                    tag,
                    depth,
                    source_range,
                });
                if matches!(
                    role,
                    ElementRole::Landmark(_) | ElementRole::Section | ElementRole::Form
                ) {
                    container_stack.push(node.id());
                }
            }
            // Open for the element's descendants (see `Cx`).
            if is_sectioning(tag) {
                cx.sectioning += 1;
            }
            if tag == Some("label") {
                cx.open_labels.push(node.id());
            }
        } else {
            if container_stack.last() == Some(&node.id()) {
                container_stack.pop();
            }
            if is_sectioning(tag) {
                cx.sectioning = cx.sectioning.saturating_sub(1);
            }
            if tag == Some("label") {
                cx.open_labels.pop();
            }
        }

        true
    });
}

fn compute_accessible_name<'a>(node: NodeRef<'a>, cx: &mut Cx<'a>, role: &str) -> Option<String> {
    // 1. aria-labelledby
    if let Some(ids) = node.attr("aria-labelledby") {
        let mut parts = Vec::new();
        for id in ids.split(is_space).filter(|s| !s.is_empty()) {
            if let Some(&(_, first)) = cx.counts.get(&Key::Id(id))
                && let Some(target) = cx.dom.get(first)
            {
                let t = cx.text_head(target);
                if !t.is_empty() {
                    parts.push(t);
                }
            }
        }
        if !parts.is_empty() {
            return Some(truncate_name(parts.join(" ")));
        }
    }

    // 2. aria-label
    if let Some(label) = node.attr("aria-label") {
        let c = collapse(label);
        if !c.is_empty() {
            return Some(truncate_name(c));
        }
    }

    let tag = node.tag_name().unwrap_or("");

    // 3. Form controls (<input>, <select>, <textarea>)
    if matches!(tag, "input" | "select" | "textarea") {
        // Associated label by id
        if let Some(id) = node.attr("id")
            && let Some(name) = cx.label_for(id)
        {
            return Some(name);
        }

        // Ancestor label
        if let Some(label) = cx.open_labels.last().and_then(|&id| cx.dom.get(id)) {
            let t = cx.text_head(label);
            if !t.is_empty() {
                return Some(truncate_name(t));
            }
        }

        let attr = |key| {
            node.attr(key)
                .map(collapse)
                .filter(|s| !s.is_empty())
                .map(truncate_name)
        };
        if tag == "input" {
            let ty = node.attr("type").unwrap_or("").trim().to_ascii_lowercase();
            match ty.as_str() {
                "image" => {
                    return attr("alt")
                        .or_else(|| attr("title"))
                        .or_else(|| Some("Submit".to_string()));
                }
                "button" | "submit" | "reset" => {
                    if !node.has_attr("value") && ty != "button" {
                        return Some(if ty == "reset" { "Reset" } else { "Submit" }.to_string());
                    }
                    return attr("value").or_else(|| attr("title"));
                }
                _ => {}
            }
        }
        return attr("title").or_else(|| attr("placeholder"));
    }

    // 4. Inner readable text (headings, buttons, links, summaries)
    if matches!(
        role,
        "heading" | "button" | "link" | "tab" | "menuitem" | "switch" | "checkbox" | "radio"
    ) {
        let t = head_text(node);
        if !t.is_empty() {
            return Some(truncate_name(t));
        }

        // Image with alt inside link/button
        for desc in node.descendants() {
            if desc.tag_name() == Some("img")
                && let Some(alt) = desc.attr("alt")
            {
                let c = collapse(alt);
                if !c.is_empty() {
                    return Some(truncate_name(c));
                }
            }
        }
    }

    // 5. Fallback title attribute
    if let Some(title) = node.attr("title") {
        let c = collapse(title);
        if !c.is_empty() {
            return Some(truncate_name(c));
        }
    }

    None
}

pub(super) fn truncate_name(mut s: String) -> String {
    const MAX_LEN: usize = MAX_NAME_LEN;
    if s.chars().count() > MAX_LEN {
        let cut = s
            .char_indices()
            .nth(MAX_LEN)
            .map(|(i, _)| i)
            .unwrap_or(s.len());
        s.truncate(cut);
        s.push('…');
    }
    s
}

fn index_siblings<'a>(
    children: impl Iterator<Item = NodeRef<'a>>,
    siblings: &mut [(u32, u32)],
    parent_groups: &mut BTreeMap<&'a str, usize>,
    tags: &mut BTreeMap<&'a str, u32>,
    buf: &mut Vec<(usize, &'a str)>,
) {
    tags.clear();
    buf.clear();
    for child in children {
        let Some(tag) = child.tag_name() else {
            continue;
        };
        let seen = tags.entry(tag).or_insert(0);
        *seen += 1;
        let idx = child.id().index();
        if let Some(slot) = siblings.get_mut(idx) {
            slot.0 = *seen;
        }
        buf.push((idx, tag));
    }
    for (&tag, &total) in tags.iter() {
        if total > 0 {
            *parent_groups.entry(tag).or_insert(0) += 1;
        }
    }
    for &(idx, tag) in buf.iter() {
        let total = tags.get(tag).copied().unwrap_or(0);
        if let Some(slot) = siblings.get_mut(idx) {
            slot.1 = total;
        }
    }
}

fn canonical_button_or_search_type(val: &str) -> Option<&'static str> {
    if val.eq_ignore_ascii_case("search") {
        Some("search")
    } else if val.eq_ignore_ascii_case("submit") {
        Some("submit")
    } else if val.eq_ignore_ascii_case("reset") {
        Some("reset")
    } else {
        None
    }
}

fn usable_attr_val(val: &str) -> bool {
    !val.trim_matches(is_space).is_empty() && !val.contains('\0')
}

fn format_id_selector(id: &str) -> String {
    if is_clean_css_ident(id) {
        format!("#{id}")
    } else {
        let mut out = String::from("[id=\"");
        escape_css_attr_val(&mut out, id);
        out.push_str("\"]");
        out
    }
}

fn synthesize_selector(node: NodeRef<'_>, cx: &Cx<'_>) -> String {
    let tag = node.tag_name().unwrap_or("");

    // 1. Unique ID
    if let Some(id) = node.attr("id")
        && usable_attr_val(id)
        && cx.unique(Key::Id(id))
    {
        return format_id_selector(id);
    }

    // 2. Unique data-testid / data-test-id
    for test_attr in &["data-testid", "data-test-id"] {
        if let Some(tid) = node.attr(test_attr)
            && usable_attr_val(tid)
            && cx.unique(Key::Attr(test_attr, tid))
        {
            let mut out = format!("[{test_attr}=\"");
            escape_css_attr_val(&mut out, tid);
            out.push_str("\"]");
            return out;
        }
    }

    // 3. Unique name attribute (e.g. input[name="q"])
    if let Some(name) = node.attr("name")
        && usable_attr_val(name)
        && cx.unique(Key::TagName(tag, name))
    {
        let mut out = String::new();
        write_css_ident(&mut out, tag);
        out.push_str("[name=\"");
        escape_css_attr_val(&mut out, name);
        out.push_str("\"]");
        return out;
    }

    // 4. Unique type attribute for search / submit / reset (matched ASCII case-insensitively)
    if matches!(tag, "input" | "button")
        && let Some(ty) = node.attr("type")
        && let Some(canon) = canonical_button_or_search_type(ty)
        && cx.unique(Key::TagType(tag, canon))
    {
        let mut out = String::new();
        write_css_ident(&mut out, tag);
        out.push_str("[type=\"");
        out.push_str(canon);
        out.push_str("\"]");
        return out;
    }

    // 5. Unique class name or tag.class
    for c in node.classes() {
        if is_clean_css_ident(c) {
            if cx.unique(Key::Class(c)) {
                return format!(".{c}");
            }
            if cx.unique(Key::TagClass(tag, c)) {
                let mut out = String::new();
                write_css_ident(&mut out, tag);
                out.push('.');
                out.push_str(c);
                return out;
            }
        }
    }

    // 6. Structural hierarchy path
    build_path_selector(node, cx)
}

/// How many steps a path selector keeps as readable context once the suffix is
/// already unique, before truncating deep wrapper chains back to that suffix.
const MAX_CONTEXT_STEPS: usize = 8;

/// One step of a path selector, from the element up.
enum Step<'a> {
    Id(&'a str),
    Tag {
        tag: &'a str,
        nth: Option<u32>,
        root: bool,
    },
}

fn build_path_selector(node: NodeRef<'_>, cx: &Cx<'_>) -> String {
    let mut steps = Vec::new();
    let mut cur = Some(node);
    let mut unique = false;
    let mut unique_len = 0usize;

    while let Some(el) = cur {
        let tag = el.tag_name().unwrap_or("");
        if tag.is_empty() {
            break;
        }
        if (tag == "html" || tag == "body") && unique && !steps.is_empty() {
            // Keep readable short paths below `body`/`html` once already unique.
            break;
        }

        // If an ancestor has a unique ID, anchor the path there.
        if !steps.is_empty()
            && let Some(id) = el.attr("id")
            && usable_attr_val(id)
            && cx.unique(Key::Id(id))
        {
            steps.push(Step::Id(id));
            break;
        }

        // Position among same-tag siblings under the parent (or roots).
        let (index, same_tag_count) = cx.siblings.get(el.id().index()).copied().unwrap_or((1, 0));
        let nth = (same_tag_count > 1).then_some(index);

        if !unique
            && (cx.unique(Key::Tag(tag)) || (same_tag_count > 1 && cx.unique_parent_group(tag)))
        {
            unique = true;
            unique_len = steps.len() + 1;
        }

        let parent = el.parent();
        let Some(p) = parent else {
            steps.push(Step::Tag {
                tag,
                nth,
                root: !unique,
            });
            break;
        };

        steps.push(Step::Tag {
            tag,
            nth,
            root: false,
        });

        if unique
            && steps.len() >= MAX_CONTEXT_STEPS
            && p.parent().is_some()
            && !matches!(p.tag_name(), Some("body" | "html"))
        {
            steps.truncate(unique_len);
            break;
        }

        cur = Some(p);
    }

    // The path can be as long as the tree is deep: write it in one string.
    let mut out = String::new();
    for (i, step) in steps.iter().rev().enumerate() {
        if i > 0 {
            out.push_str(" > ");
        }
        match *step {
            Step::Id(id) => {
                if is_clean_css_ident(id) {
                    out.push('#');
                    out.push_str(id);
                } else {
                    out.push_str("[id=\"");
                    escape_css_attr_val(&mut out, id);
                    out.push_str("\"]");
                }
            }
            Step::Tag { tag, nth, root } => {
                write_css_ident(&mut out, tag);
                if root {
                    out.push_str(":root");
                }
                if let Some(index) = nth {
                    out.push_str(":nth-of-type(");
                    push_usize(&mut out, index as usize);
                    out.push(')');
                }
            }
        }
    }
    out
}

fn is_clean_css_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_digit() {
        return false;
    }
    if first == '-' {
        if let Some(second) = chars.next() {
            if second.is_ascii_digit() || second == '-' {
                return false;
            }
        } else {
            return false;
        }
    }
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn write_css_ident(out: &mut String, s: &str) {
    if is_clean_css_ident(s) {
        out.push_str(s);
        return;
    }
    for (i, ch) in s.char_indices() {
        let code = ch as u32;
        if code <= 0x1f
            || ch == '\x7f'
            || (i == 0 && ch.is_ascii_digit())
            || (i == 1 && ch.is_ascii_digit() && s.starts_with('-'))
            || (i == 0 && ch == '-' && s.len() == 1)
        {
            push_hex_escape(out, code);
        } else if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || !ch.is_ascii() {
            out.push(ch);
        } else {
            out.push('\\');
            out.push(ch);
        }
    }
}

fn escape_css_attr_val(out: &mut String, val: &str) {
    for c in val.chars() {
        let code = c as u32;
        if c == '"' || c == '\\' {
            out.push('\\');
            out.push(c);
        } else if code <= 0x1f || c == '\x7f' {
            push_hex_escape(out, code);
        } else {
            out.push(c);
        }
    }
}

fn push_hex_escape(out: &mut String, code: u32) {
    const HEX: [u8; 16] = *b"0123456789abcdef";
    out.push('\\');
    let mut started = false;
    for shift in [28u32, 24, 20, 16, 12, 8, 4, 0] {
        let nib = ((code >> shift) & 0xf) as usize;
        if nib != 0 || started || shift == 0 {
            started = true;
            if let Some(&ch) = HEX.get(nib) {
                out.push(ch as char);
            }
        }
    }
    out.push(' ');
}

fn push_usize(out: &mut String, mut n: usize) {
    if n == 0 {
        out.push('0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = 0;
    while n > 0 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        out.push(buf[i] as char);
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u");
                const HEX: [u8; 16] = *b"0123456789abcdef";
                for shift in [12u32, 8, 4, 0] {
                    let nib = (((c as u32) >> shift) & 0xf) as usize;
                    out.push(HEX[nib] as char);
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod oracle;
#[cfg(test)]
mod tests;
