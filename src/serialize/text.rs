//! Readable plain text (`to_text`): roughly what a person reads on the page.
//!
//! Not `textContent`: hidden elements (`<head>`, `<script>`, `<style>`, …) are
//! dropped, whitespace collapses as in a browser, block elements start a new
//! line and paragraphs are separated by one blank line, `<br>` breaks the line,
//! table cells are tab-separated, a `<select>` reads as the option it shows,
//! and `<pre>`/`<textarea>` text is kept verbatim. One iterative pass over the
//! tree (`walk`), so depth is no concern.
//!
//! [`TextOptions`] (`to_text_with`) changes the layout through a [`Layout`]
//! the writer is generic over: `to_text` uses [`Plain`], whose hooks do
//! nothing and compile away, so a build that never calls `to_text_with` (the
//! WebAssembly module) has none of the options' code.

use alloc::string::String;
use alloc::vec::Vec;

use super::{is_space, push_verbatim, shown_option, skip_newline, walk, without_soft_hyphens};
use crate::node::{NodeId, NodeKind};
use crate::tags::{self, Display};
use crate::tree::{Dom, NodeRef};

/// A column of an aligned table ([`TextOptions::aligned_tables`]) is padded
/// to at most this many characters; a longer cell runs past it. This keeps
/// one long cell from padding every row of its column (output linear in the
/// table's size).
const MAX_COLUMN: usize = 60;

/// Options for [`Dom::to_text_with`]: plain text laid out for a terminal or
/// an email preview. Built with [`TextOptions::new`] and its setters (more
/// options may be added, so the struct cannot be built with a literal); the
/// defaults give exactly [`Dom::to_text`].
///
/// ```
/// use domq::TextOptions;
///
/// let dom = domq::parse(
///     "<p>Plain text, wrapped where it gets long.</p>\
///      <table><tr><th>Name<th>Qty<tr><td>Apples<td>3</table>\
///      <p>Email: <input type=email placeholder='you@example.com'></p>\
///      <p><input type=checkbox checked> Subscribe</p>",
/// );
/// let opts = TextOptions::new().wrap(24).aligned_tables(true).form_fields(true);
/// assert_eq!(
///     dom.to_text_with(&opts),
///     "Plain text, wrapped\nwhere it gets long.\n\n\
///      Name    Qty\nApples  3\n\n\
///      Email:\n[ you@example.com ]\n\n[x] Subscribe",
/// );
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextOptions {
    /// Wrap lines of running text at this many characters; see
    /// [`TextOptions::wrap`]. `None` (the default) does not wrap.
    pub wrap: Option<usize>,
    /// Lay tables out as aligned columns; see
    /// [`TextOptions::aligned_tables`].
    pub aligned_tables: bool,
    /// Show form fields as `[ value ]`; see [`TextOptions::form_fields`].
    pub form_fields: bool,
    /// Show `<noscript>` content (`Some(true)`), hide it (`Some(false)`), or
    /// show it only when it holds the page's content (`None`, the default);
    /// see [`TextOptions::noscript`].
    pub noscript: Option<bool>,
}

impl TextOptions {
    /// The default options, which give exactly [`Dom::to_text`].
    ///
    /// ```
    /// let dom = domq::parse("<p>a</p><table><tr><td>b<td>c</table>");
    /// assert_eq!(dom.to_text_with(&domq::TextOptions::new()), dom.to_text());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Wrap lines of running text at `width` characters, breaking at spaces
    /// (0 turns wrapping off). A word longer than the width gets a line of
    /// its own and is not broken. Verbatim text (`<pre>`, `<textarea>`) and
    /// tables are left as they are. Characters are counted, not their
    /// display width.
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse("<p>one two three four five</p><pre>a  very  long  line</pre>");
    /// assert_eq!(
    ///     dom.to_text_with(&TextOptions::new().wrap(9)),
    ///     "one two\nthree\nfour five\n\na  very  long  line",
    /// );
    /// ```
    pub fn wrap(mut self, width: usize) -> Self {
        self.wrap = (width > 0).then_some(width);
        self
    }

    /// Lay each table out as a grid of aligned columns, two spaces apart,
    /// instead of one line per row with tab-separated cells. The grid comes
    /// from [`NodeRef::table_rows`], so a cell spanning several columns or
    /// rows is repeated in each, and every column stays in line. A cell is
    /// written on one line (its line breaks become spaces), a caption goes
    /// on the line above, and a column is padded to at most 60 characters (a
    /// longer cell runs past it). A table that holds another table (a layout
    /// table) is written as usual, and the tables inside it are aligned.
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse(
    ///     "<table><caption>Stock</caption>\
    ///      <tr><th>Fruit<th>Count<th>Note\
    ///      <tr><td>Apples<td>3<td>\
    ///      <tr><td colspan=2>Pears, unknown<td>ask</table>",
    /// );
    /// assert_eq!(
    ///     dom.to_text_with(&TextOptions::new().aligned_tables(true)),
    ///     "Stock\n\
    ///      Fruit           Count           Note\n\
    ///      Apples          3\n\
    ///      Pears, unknown  Pears, unknown  ask",
    /// );
    /// ```
    pub fn aligned_tables(mut self, on: bool) -> Self {
        self.aligned_tables = on;
        self
    }

    /// Show form fields, which [`Dom::to_text`] leaves out: an `<input>` as
    /// `[ value ]` (its value, else its placeholder; `[ ]` when it has
    /// neither), a checkbox as `[x]` or `[ ]` and a radio button as `(x)` or
    /// `( )`, a `<select>` as `[ option ]` (the option it shows), and a
    /// `<textarea>` as `[ text ]`. A submit or reset button without a value
    /// reads `[ Submit ]` or `[ Reset ]`, an image button its alt text.
    /// Hidden inputs are left out, and so is a password's value.
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse(
    ///     "<form><label>Name</label><input name=n value='Ada'>\
    ///      <label>Size</label><select><option>S<option selected>M</select>\
    ///      <input type=radio name=r checked> Yes <input type=radio name=r> No\
    ///      <input type=hidden value=token><input type=password value=secret>\
    ///      <textarea>Hi</textarea><input type=submit></form>",
    /// );
    /// assert_eq!(
    ///     dom.to_text_with(&TextOptions::new().form_fields(true)),
    ///     "Name [ Ada ] Size [ M ] (x) Yes ( ) No [ ]\n[ Hi ]\n[ Submit ]",
    /// );
    /// ```
    pub fn form_fields(mut self, on: bool) -> Self {
        self.form_fields = on;
        self
    }

    /// Always show `<noscript>` content (`true`), as a browser with scripts
    /// off does, or always hide it (`false`), as one with scripts on does.
    /// By default it is shown only when it holds more of the page's text
    /// than the rest (a page that renders with script and ships its content
    /// in `<noscript>`), and hidden otherwise (a "please enable JavaScript"
    /// notice).
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse(
    ///     "<p>The article, longer than the notice.</p><noscript>Enable JavaScript.</noscript>",
    /// );
    /// assert_eq!(dom.to_text(), "The article, longer than the notice.");
    /// assert_eq!(
    ///     dom.to_text_with(&TextOptions::new().noscript(true)),
    ///     "The article, longer than the notice.\n\nEnable JavaScript.",
    /// );
    /// assert_eq!(dom.to_text_with(&TextOptions::new().noscript(false)), dom.to_text());
    /// ```
    pub fn noscript(mut self, show: bool) -> Self {
        self.noscript = Some(show);
        self
    }
}

impl Dom {
    /// The document as readable plain text, laid out by `options`; see
    /// [`TextOptions`] and [`Dom::to_text`].
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse("<table><tr><td>a<td>bb<tr><td>ccc<td>d</table>");
    /// assert_eq!(dom.to_text(), "a\tbb\nccc\td");
    /// let opts = TextOptions::new().aligned_tables(true);
    /// assert_eq!(dom.to_text_with(&opts), "a    bb\nccc  d");
    /// ```
    pub fn to_text_with(&self, options: &TextOptions) -> String {
        let mut text = Text {
            noscript: options
                .noscript
                .unwrap_or_else(|| self.noscript_is_content()),
            layout: Options::new(options),
            ..Text::default()
        };
        for root in self.roots() {
            walk(root, |node, enter| text.visit(node, enter));
        }
        text.finish()
    }
}

impl NodeRef<'_> {
    /// This node's subtree as readable plain text, laid out by `options`;
    /// see [`TextOptions`] and [`NodeRef::to_text`].
    ///
    /// ```
    /// use domq::TextOptions;
    ///
    /// let dom = domq::parse("<form><p>Qty <input value=2></p></form>");
    /// let p = dom.find_by_tag("p").next().unwrap();
    /// assert_eq!(p.to_text_with(&TextOptions::new().form_fields(true)), "Qty [ 2 ]");
    /// ```
    pub fn to_text_with(&self, options: &TextOptions) -> String {
        let mut text = Text {
            root: Some(self.id()),
            noscript: options
                .noscript
                .unwrap_or_else(|| self.dom().noscript_is_content()),
            layout: Options::new(options),
            ..Text::default()
        };
        walk(*self, |node, enter| text.visit(node, enter));
        text.finish()
    }
}

impl Dom {
    /// The document as readable plain text.
    ///
    /// Unlike [`NodeRef::text_content`], this is what a reader sees: no
    /// `<head>`/`<script>`/`<style>` content, no element hidden by a `hidden`
    /// attribute or an inline `display: none` / `visibility: hidden` (as a
    /// browser's `innerText`; text hidden from people never reaches an LLM
    /// either), whitespace collapsed, a new line
    /// for each block element, a blank line between paragraphs, `<br>` as a line
    /// break, tab-separated table cells, a `<select>` as the option it shows
    /// (the `selected` one, else the first) and `<pre>` kept verbatim. The
    /// result has no trailing whitespace on lines, no runs of blank lines, and
    /// no leading or trailing blank lines.
    ///
    /// ```
    /// let dom = domq::parse(
    ///     "<head><title>T</title></head><h1>Hello</h1>\
    ///      <p>Some   <b>bold</b>\n text.<br>Next line.</p><script>x()</script>\
    ///      <label>Size</label><select><option>S<option selected>M</select>",
    /// );
    /// assert_eq!(dom.to_text(), "Hello\n\nSome bold text.\nNext line.\n\nSize M");
    /// ```
    pub fn to_text(&self) -> String {
        let mut text: Text = Text {
            noscript: self.noscript_is_content(),
            ..Text::default()
        };
        for root in self.roots() {
            walk(root, |node, enter| text.visit(node, enter));
        }
        text.finish()
    }
}

impl NodeRef<'_> {
    /// This node's subtree as readable plain text; see [`Dom::to_text`].
    ///
    /// Hidden elements are left out only *inside* the node: called on a
    /// `<title>`, `<script>`, `<style>` or `<template>` itself, it returns
    /// that element's text — the page title, or the script's or style
    /// sheet's source as written (not collapsed).
    ///
    /// ```
    /// let dom = domq::parse("<ul><li>One</li><li>Two <i>too</i></li></ul>");
    /// assert_eq!(dom.root().unwrap().to_text(), "One\nTwo too");
    ///
    /// let dom = domq::parse(
    ///     "<head><title> My  page </title><script>\nif (a  < b) {}\n</script></head>",
    /// );
    /// assert_eq!(dom.find_by_tag("title").next().unwrap().to_text(), "My page");
    /// assert_eq!(dom.find_by_tag("script").next().unwrap().to_text(), "if (a  < b) {}");
    /// assert_eq!(dom.find_by_tag("head").next().unwrap().to_text(), ""); // hidden inside
    /// ```
    pub fn to_text(&self) -> String {
        let mut text: Text = Text {
            root: Some(self.id()),
            noscript: self.dom().noscript_is_content(),
            ..Text::default()
        };
        walk(*self, |node, enter| text.visit(node, enter));
        text.finish()
    }
}

impl NodeRef<'_> {
    /// The start of [`NodeRef::to_text`]: it stops walking once `chars`
    /// characters that are not whitespace are in, instead of reading a whole
    /// subtree to use its first words. The result is cut at a node boundary,
    /// so it can be longer than `chars`, but `chars` characters of
    /// whitespace-collapsed text taken from it are the same as from the full
    /// text.
    pub(crate) fn text_head(self, chars: usize) -> String {
        let mut text: Text = Text {
            root: Some(self.id()),
            noscript: self.dom().noscript_is_content(),
            ..Text::default()
        };
        // How much of `text.out` has been counted, and how many characters.
        let (mut counted, mut seen) = (0, 0);
        walk(self, |node, enter| {
            if seen >= chars {
                return false;
            }
            let descend = text.visit(node, enter);
            // A closing `<pre>` can trim trailing whitespace, which is not
            // counted, so `counted` may be past the end: clamp it.
            counted = counted.min(text.out.len());
            if let Some(new) = text.out.get(counted..) {
                // `finish` trims Unicode whitespace, so count only what stays.
                seen += new.chars().filter(|c| !c.is_whitespace()).count();
            }
            counted = text.out.len();
            descend
        });
        text.finish()
    }
}

#[derive(Default)]
struct Text<L = Plain> {
    out: String,
    /// Newlines owed before the next visible text (at most 2: one blank line).
    breaks: u8,
    /// Tabs owed before the next visible text (table cells).
    tabs: u32,
    /// A collapsed run of whitespace is pending.
    space: bool,
    /// Depth of `<pre>`/`<textarea>`, inside which whitespace is kept.
    pre: u32,
    /// Depth of `<code>`, inside which soft hyphens are preserved.
    code: u32,
    /// The next verbatim text opens a `<pre>`: drop one leading newline.
    fresh: bool,
    /// Depth of lists; a nested list has no blank lines around it.
    lists: u32,
    /// At the start of a table cell, whose separator (tab or row break) is
    /// already owed: a block opening inside it adds no line break.
    cell: bool,
    /// The node `NodeRef::to_text` was called on: shown even if hidden.
    root: Option<NodeId>,
    /// `<noscript>` holds the document's content (see
    /// [`super::noscript_is_content`]): show it as a block.
    noscript: bool,
    /// What [`TextOptions`] changes.
    layout: L,
}

impl<L: Layout> Text<L> {
    fn visit(&mut self, node: NodeRef<'_>, enter: bool) -> bool {
        let tag = match node.kind() {
            NodeKind::Element { tag } => tag,
            NodeKind::Text(t) if self.pre > 0 => {
                self.verbatim(t);
                return false;
            }
            NodeKind::Text(t) => {
                self.collapse(t);
                return false;
            }
            NodeKind::Comment(_) | NodeKind::Doctype(_) => return false,
        };
        let list = matches!(tag, "ul" | "ol" | "menu" | "dl");
        if list && !enter {
            self.lists = self.lists.saturating_sub(1);
        }
        let root = self.root == Some(node.id());
        if !root && node.hides_itself() {
            return false;
        }
        let display = match tag {
            "noscript" if self.noscript => Display::Block,
            _ => tags::display(tag),
        };
        match display {
            Display::Hidden if !root => return false,
            // The node itself, though hidden: a block. A `<script>` or
            // `<style>` reads verbatim, as its source.
            Display::Hidden => {
                self.newlines(1);
                if matches!(tag, "script" | "style") {
                    if enter {
                        self.pre += 1;
                        self.fresh = true;
                    } else {
                        self.pre = self.pre.saturating_sub(1);
                    }
                }
            }
            Display::Paragraph if list && self.lists > 0 => self.newlines(1),
            Display::Paragraph => self.newlines(2),
            Display::Block => self.newlines(1),
            Display::Inline => {}
        }
        if list && enter {
            self.lists += 1;
        }
        if let Some(descend) = L::element(self, node, tag, enter) {
            return descend;
        }
        match tag {
            "br" if enter && self.pre > 0 => {
                self.fresh = false;
                self.content();
                self.out.push('\n');
            }
            "br" if enter => self.breaks = (self.breaks + 1).min(2),
            "code" if enter => self.code += 1,
            "code" => self.code = self.code.saturating_sub(1),
            // The option it shows, set off from a label that runs into it.
            "select" => {
                self.space = true;
                shown_option(node, &mut |n, enter| self.visit(n, enter));
                return false;
            }
            "pre" | "textarea" if enter => {
                self.pre += 1;
                self.fresh = true;
            }
            "pre" | "textarea" => {
                self.pre = self.pre.saturating_sub(1);
                // Trailing blank lines inside a `<pre>` are not content.
                let end = self.out.trim_end().len();
                self.out.truncate(end);
            }
            "td" | "th" if enter => {
                if is_cell(node.prev_element_sibling()) {
                    self.breaks = 0;
                    self.tabs += 1;
                }
                self.cell = true;
            }
            "td" | "th" => {
                // Breaks owed after the cell's own text (a closing `<p>`, a
                // trailing `<br>`) end with the cell: the next cell or row
                // decides what follows. An empty cell keeps its row's break.
                if !self.cell {
                    self.breaks = 0;
                }
                self.cell = false;
            }
            _ => {}
        }
        true
    }

    fn newlines(&mut self, n: u8) {
        if !self.cell {
            self.breaks = self.breaks.max(n);
            self.tabs = 0;
        }
    }

    fn collapse(&mut self, text: &str) {
        let filtered;
        let text = if self.code > 0 {
            text
        } else {
            filtered = without_soft_hyphens(text);
            &filtered
        };
        for (i, word) in text.split(is_space).enumerate() {
            if i > 0 {
                self.space = true;
            }
            if !word.is_empty() {
                L::word(self, word);
                self.content();
                self.out.push_str(word);
            }
        }
    }

    fn verbatim(&mut self, text: &str) {
        let text = if core::mem::take(&mut self.fresh) {
            skip_newline(text)
        } else {
            text
        };
        if !text.is_empty() {
            self.content();
            push_verbatim(&mut self.out, text);
        }
    }

    /// Settle the pending separators before visible text.
    fn content(&mut self) {
        if self.out.is_empty() {
            // Nothing to separate from: leading separators are dropped.
        } else if self.breaks > 0 {
            // Newlines already there (from `<pre>` text) count; look no further
            // back than needed, or long blank runs would make this quadratic.
            let want = usize::from(self.breaks);
            let have = self
                .out
                .bytes()
                .rev()
                .take(want)
                .take_while(|&b| b == b'\n')
                .count();
            for _ in have..want {
                self.out.push('\n');
            }
            for _ in 0..self.tabs {
                self.out.push('\t');
            }
        } else if self.tabs > 0 {
            for _ in 0..self.tabs {
                self.out.push('\t');
            }
        } else if self.space && !self.out.ends_with('\n') {
            self.out.push(' ');
        }
        self.breaks = 0;
        self.tabs = 0;
        self.space = false;
        self.cell = false;
    }

    fn finish(mut self) -> String {
        let end = self.out.trim_end().len();
        self.out.truncate(end);
        // Only `<pre>` text can open with blank lines; drop them but keep the
        // first line's indentation.
        let first = self.out.find(|c: char| !c.is_whitespace()).unwrap_or(0);
        let start = self
            .out
            .get(..first)
            .and_then(|lead| lead.rfind('\n'))
            .map_or(0, |i| i + 1);
        self.out.drain(..start);
        self.out
    }
}

fn is_cell(node: Option<NodeRef<'_>>) -> bool {
    matches!(node.and_then(|n| n.tag_name()), Some("td" | "th"))
}

/// What [`TextOptions`] changes, as hooks [`Text`] calls: [`Plain`] for
/// `to_text`, whose hooks do nothing, and [`Options`] for `to_text_with`.
/// `Text` is generic over it (and holds its state), so `to_text` compiles
/// to what it was without the options.
trait Layout: Sized {
    /// An element opens (`enter`) or closes, after the line breaks its
    /// display owes. `Some(descend)` when the hook wrote the element itself.
    fn element(text: &mut Text<Self>, node: NodeRef<'_>, tag: &str, enter: bool) -> Option<bool>;
    /// `word` of running text is next, after a space when `text.space`.
    fn word(text: &mut Text<Self>, word: &str);
}

/// The layout of [`Dom::to_text`]: nothing changed.
#[derive(Default)]
struct Plain;

impl Layout for Plain {
    fn element(_: &mut Text<Self>, _: NodeRef<'_>, _: &str, _: bool) -> Option<bool> {
        None
    }

    fn word(_: &mut Text<Self>, _: &str) {}
}

/// The [`Layout`] of [`TextOptions`].
#[derive(Default)]
struct Options {
    options: TextOptions,
    /// Depth of tables written as tab-separated rows, which are not wrapped.
    tables: u32,
    /// The column at byte `seen` of the output, which is where the output
    /// ended when it was last measured.
    col: usize,
    seen: usize,
}

impl Options {
    fn new(options: &TextOptions) -> Self {
        Options {
            options: options.clone(),
            ..Options::default()
        }
    }

    /// The column the output ends at, in characters. Only what was added
    /// since the last call is read, so measuring is linear overall.
    fn column(&mut self, out: &str) -> usize {
        let new = match out.get(self.seen..) {
            Some(new) => new,
            // Cut back since (a `<pre>` drops its trailing blank lines):
            // measure the last line again.
            None => {
                self.col = 0;
                out.get(out.rfind('\n').map_or(0, |i| i + 1)..)
                    .unwrap_or("")
            }
        };
        for c in new.chars() {
            self.col = if c == '\n' { 0 } else { self.col + 1 };
        }
        self.seen = out.len();
        self.col
    }

    /// A `<select>` as `[ option ]`: the content of the option it shows.
    fn select(text: &mut Text<Self>, select: NodeRef<'_>) {
        text.content();
        text.out.push('[');
        // The option's text, after a space, on the line the bracket opened.
        text.space = true;
        shown_option(select, &mut |n, enter| text.visit(n, enter));
        text.space = false;
        text.breaks = 0;
        text.out.push_str(" ]");
    }
}

impl Layout for Options {
    fn element(text: &mut Text<Self>, node: NodeRef<'_>, tag: &str, enter: bool) -> Option<bool> {
        let options = &text.layout.options;
        match tag {
            "table" if !enter => {
                text.layout.tables = text.layout.tables.saturating_sub(1);
                None
            }
            "table" if options.aligned_tables && !holds_table(node) => {
                write_grid(text, node);
                Some(false)
            }
            "table" => {
                text.layout.tables += 1;
                None
            }
            "input" | "select" | "textarea" if enter && options.form_fields => {
                // A field is a box on the page: set it off from what runs
                // into it on either side.
                text.space = true;
                match tag {
                    "select" => Options::select(text, node),
                    "textarea" => {
                        let value = node.text_content();
                        let value = skip_newline(&value).trim_end();
                        text.content();
                        text.out.push('[');
                        if !value.is_empty() {
                            text.out.push(' ');
                            push_verbatim(&mut text.out, value);
                        }
                        text.out.push_str(" ]");
                        // Its block ends here: it is not walked into.
                        text.newlines(1);
                    }
                    _ => {
                        if let Some(field) = input_field(node) {
                            Options::word(text, &field);
                            text.content();
                            text.out.push_str(&field);
                        }
                    }
                }
                text.space = true;
                Some(false)
            }
            _ => None,
        }
    }

    fn word(text: &mut Text<Self>, word: &str) {
        let Some(width) = text.layout.options.wrap else {
            return;
        };
        // Only where a space would go: a line break owed or a table cell's
        // tab already separates the word.
        if text.layout.tables > 0 || !text.space || text.breaks > 0 || text.tabs > 0 {
            return;
        }
        let col = text.layout.column(&text.out);
        if col > 0 && col + 1 + word.chars().count() > width {
            text.breaks = 1;
        }
    }
}

/// Whether a `<table>` holds another one. Stops at the first, so checking
/// every table of a page reads each node at most once (a node is read only
/// by the innermost table around it).
fn holds_table(table: NodeRef<'_>) -> bool {
    table.descendants().any(|n| n.tag_name() == Some("table"))
}

/// An `<input>` as [`TextOptions::form_fields`] shows it; `None` for a
/// hidden one.
fn input_field(input: NodeRef<'_>) -> Option<String> {
    let kind = input.attr("type").unwrap_or("").trim();
    let is = |k: &str| kind.eq_ignore_ascii_case(k);
    let attr = |name: &str| input.attr(name).filter(|v| !v.trim().is_empty());
    if is("hidden") {
        return None;
    }
    let checked = input.has_attr("checked");
    let label = match () {
        () if is("checkbox") => return Some(String::from(if checked { "[x]" } else { "[ ]" })),
        () if is("radio") => return Some(String::from(if checked { "(x)" } else { "( )" })),
        () if is("password") => attr("placeholder"),
        () if is("submit") => attr("value").or(Some("Submit")),
        () if is("reset") => attr("value").or(Some("Reset")),
        () if is("image") => attr("alt"),
        () => attr("value").or_else(|| attr("placeholder")),
    };
    let mut field = String::from("[");
    for word in label
        .unwrap_or("")
        .split(is_space)
        .filter(|w| !w.is_empty())
    {
        field.push(' ');
        field.push_str(word);
    }
    field.push_str(" ]");
    Some(field)
}

/// Write `table` as aligned columns ([`TextOptions::aligned_tables`]), as a
/// paragraph of its own.
fn write_grid(text: &mut Text<Options>, table: NodeRef<'_>) {
    let one_line = |s: &str| {
        let mut line = String::new();
        for word in s.split_whitespace() {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        line
    };
    let rows: Vec<Vec<String>> = table
        .table_rows()
        .iter()
        .map(|row| row.iter().map(|cell| one_line(cell)).collect())
        .collect();
    let mut widths: Vec<usize> = Vec::new();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            let width = cell.chars().count().min(MAX_COLUMN);
            match widths.get_mut(i) {
                Some(w) => *w = (*w).max(width),
                None => widths.push(width),
            }
        }
    }
    let mut grid = String::new();
    let caption = table
        .child_elements()
        .find(|c| c.tag_name() == Some("caption"))
        .map(|c| one_line(&c.to_text()))
        .unwrap_or_default();
    if !caption.is_empty() {
        grid.push_str(&caption);
        grid.push('\n');
    }
    for row in &rows {
        let start = grid.len();
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                // Pad the cell before to its column's width.
                let before = row.get(i - 1).map_or(0, |c| c.chars().count());
                let width = widths.get(i - 1).copied().unwrap_or(0);
                for _ in before..width {
                    grid.push(' ');
                }
                grid.push_str("  ");
            }
            grid.push_str(cell);
        }
        let end = grid.trim_end().len().max(start);
        grid.truncate(end);
        if grid.len() > start {
            grid.push('\n');
        }
    }
    let end = grid.trim_end().len();
    grid.truncate(end);
    if !grid.is_empty() {
        text.content();
        text.out.push_str(&grid);
    }
    // Its paragraph ends here: the table is not walked into.
    text.newlines(2);
}
