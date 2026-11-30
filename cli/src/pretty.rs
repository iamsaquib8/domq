//! Indented HTML output for `--pretty`.
//!
//! Laid out the way prettier formats HTML: block elements start on a line of
//! their own and indent what they hold; text and inline (phrasing) elements
//! flow together, wrapped at [`WIDTH`] columns only where the source already
//! has whitespace. Whitespace is added or dropped only where a block boundary
//! hides it, so the output reads the same as the input (`domq -t`) and parses
//! to the same tree, give or take whitespace between blocks. Whitespace-
//! sensitive elements (`<pre>`, `<textarea>`, `<script>`, `<style>`, …) are
//! written byte for byte.
//!
//! The tree is flattened into tokens with an explicit stack and laid out in
//! linear passes, so arbitrarily deep documents can't overflow the stack.

use domq::{NodeKind, NodeRef};

const INDENT: &str = "  ";
/// Lines are filled up to this many columns, where whitespace allows.
const WIDTH: usize = 80;
/// Indentation stops growing past this depth, so pathological nesting can't
/// make the output quadratic in size.
const MAX_INDENT: usize = 32;
/// The width of a token that spans lines: it never fits on one.
const MULTILINE: usize = usize::MAX / 4;

/// Append an indented rendering of `nodes`, laid out as siblings (the roots
/// of a document, or a single match), to `out`.
pub fn write<'a>(nodes: impl IntoIterator<Item = NodeRef<'a>>, out: &mut String) {
    let tokens = Tokens::build(nodes);
    // Nothing ends a `<plaintext>`: the output stops with it, without the
    // ancestors' end tags or a newline, which would read back as its text.
    if !tokens.list.is_empty() && !Layout::new(&tokens).write(out) {
        out.push('\n');
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A start tag; `end` is the index of its end tag.
    Start { end: usize },
    /// An end tag; `start` is the index of its start tag.
    End { start: usize },
    /// A word, comment, doctype, void element or verbatim element.
    Atom,
}

/// What `domq`'s `to_text` does at a token, and how it is laid out.
#[derive(Clone, Copy, Default)]
struct Flags {
    /// Text `to_text` may show: whitespace before it and after it are
    /// separate runs, each collapsing to one space (or vanishing).
    content: bool,
    /// `to_text` starts a new line just before / just after the token, so a
    /// run of whitespace reaching it is invisible. On a token that is not
    /// content, either one covers the whole run around it.
    breaks_before: bool,
    breaks_after: bool,
    /// Laid out on a line of its own (where whitespace around it is free).
    own_line: bool,
}

struct Token {
    /// Where the token's text is in [`Tokens::buf`].
    text: core::ops::Range<usize>,
    /// Columns it takes, or [`MULTILINE`].
    width: usize,
    depth: usize,
    kind: Kind,
    flags: Flags,
    /// A `<br>`: in a broken line, the line breaks after it.
    br: bool,
}

/// The whitespace before a token.
#[derive(Clone, Copy, Default)]
struct Sep {
    /// The source has whitespace here.
    space: bool,
    /// Whitespace here is invisible: it can be added or dropped.
    free: bool,
}

/// Where a node sits, as far as `to_text` is concerned.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent {
    Other,
    /// `<head>`: nothing in it is ever shown.
    Head,
    /// A `<tr>` holding only cells, whitespace and comments.
    Row,
}

#[derive(Clone, Copy)]
struct Ctx {
    parent: Parent,
    /// Inside a table cell that is not in a [`Parent::Row`]. `to_text` holds
    /// back line breaks at the start of a cell and drops those at its end,
    /// so a block in a stray cell may not break the line at all.
    strict: bool,
}

enum Step<'a> {
    Open(NodeRef<'a>, usize, Ctx),
    Close {
        start: usize,
        tag: &'a str,
        depth: usize,
        flags: Flags,
    },
}

#[derive(Default)]
struct Tokens {
    buf: String,
    list: Vec<Token>,
    /// `seps[i]` is the whitespace before `list[i]`.
    seps: Vec<Sep>,
    /// Whitespace is pending before the next token.
    space: bool,
    /// The first `<plaintext>`: everything after it would be its text.
    plaintext: Option<usize>,
}

impl Tokens {
    fn build<'a>(nodes: impl IntoIterator<Item = NodeRef<'a>>) -> Self {
        let mut tokens = Tokens::default();
        let root = Ctx {
            parent: Parent::Other,
            strict: false,
        };
        let mut stack: Vec<Step<'a>> = nodes.into_iter().map(|n| Step::Open(n, 0, root)).collect();
        stack.reverse();
        while let Some(step) = stack.pop() {
            match step {
                Step::Open(n, depth, ctx) => tokens.open(n, depth, ctx, &mut stack),
                Step::Close {
                    start,
                    tag,
                    depth,
                    flags,
                } => {
                    let end = tokens.list.len();
                    if let Some(t) = tokens.list.get_mut(start) {
                        t.kind = Kind::Start { end };
                    }
                    tokens.push(&format!("</{tag}>"), depth, Kind::End { start }, flags);
                }
            }
        }
        tokens.mark_free();
        tokens
    }

    fn push(&mut self, text: &str, depth: usize, kind: Kind, flags: Flags) -> usize {
        let from = self.buf.len();
        self.buf.push_str(text);
        self.seps.push(Sep {
            space: core::mem::take(&mut self.space),
            free: false,
        });
        self.list.push(Token {
            text: from..self.buf.len(),
            width: if text.contains('\n') {
                MULTILINE
            } else {
                text.chars().count()
            },
            depth,
            kind,
            flags,
            br: false,
        });
        self.list.len() - 1
    }

    fn open<'a>(&mut self, n: NodeRef<'a>, depth: usize, ctx: Ctx, stack: &mut Vec<Step<'a>>) {
        let in_head = ctx.parent == Parent::Head;
        let tag = match n.kind() {
            NodeKind::Element { tag } => tag,
            NodeKind::Text(_) => {
                let html = n.to_html();
                for (i, word) in html.split(is_space).enumerate() {
                    if i > 0 {
                        self.space = true;
                    }
                    if !word.is_empty() {
                        let flags = Flags {
                            content: true,
                            ..Flags::default()
                        };
                        self.push(word, depth, Kind::Atom, flags);
                    }
                }
                return;
            }
            NodeKind::Comment(_) | NodeKind::Doctype(_) => {
                let flags = Flags {
                    content: false,
                    breaks_before: in_head,
                    breaks_after: in_head,
                    own_line: in_head,
                };
                self.push(&n.to_html(), depth, Kind::Atom, flags);
                return;
            }
        };
        let display = display(tag);
        let block = display == Display::Block;
        let cell = matches!(tag, "td" | "th");
        let row_cell = cell && ctx.parent == Parent::Row;
        // `to_text` never reads it, so whitespace inside it is invisible.
        let skipped = display == Display::Hidden && tag != "noscript";
        // `to_text` may or may not read it: `<noscript>` is a block or hidden
        // depending on the document, and so is an element whose attributes
        // might hide it.
        let unsure = !skipped && (tag == "noscript" || veiled(n));
        let own_line = block || cell || in_head || matches!(tag, "head" | "template" | "noscript");

        if is_void(tag) || verbatim(tag) || keeps_space(n) {
            let content = !skipped && !is_void(tag);
            let shown = !skipped && !unsure && !ctx.strict;
            let breaks = in_head || (shown && (block || tag == "br"));
            let flags = Flags {
                content,
                breaks_before: breaks,
                breaks_after: breaks,
                own_line,
            };
            let i = self.push(&n.to_html(), depth, Kind::Atom, flags);
            if let Some(t) = self.list.get_mut(i) {
                t.br = tag == "br";
            }
            if tag == "plaintext" && self.plaintext.is_none() {
                self.plaintext = Some(i);
            }
            return;
        }

        let (open, close) = if skipped || unsure {
            // Its tags bound the whitespace runs: what is inside never
            // breaks a line outside it.
            let inside = if skipped {
                matches!(tag, "head" | "template")
            } else {
                !ctx.strict && (block || row_cell || tag == "noscript")
            };
            (
                Flags {
                    content: true,
                    breaks_before: in_head,
                    breaks_after: inside,
                    own_line,
                },
                Flags {
                    content: true,
                    breaks_before: inside,
                    breaks_after: in_head,
                    own_line,
                },
            )
        } else {
            let breaks = in_head || (!ctx.strict && (block || row_cell));
            let flags = Flags {
                content: false,
                breaks_before: breaks,
                breaks_after: breaks,
                own_line,
            };
            (flags, flags)
        };
        let start = self.push(&start_tag(n, tag), depth, Kind::Start { end: 0 }, open);
        stack.push(Step::Close {
            start,
            tag,
            depth,
            flags: close,
        });
        let strict = ctx.strict || (cell && !row_cell);
        let parent = if tag == "head" {
            Parent::Head
        } else if tag == "tr" && !strict && only_cells(n) {
            Parent::Row
        } else {
            Parent::Other
        };
        let child_ctx = Ctx { parent, strict };
        let mut child = n.last_child();
        while let Some(c) = child {
            stack.push(Step::Open(c, depth + 1, child_ctx));
            child = c.prev_sibling();
        }
    }

    /// Mark the whitespace `to_text` cannot see: each run between two
    /// pieces of content in which some token breaks the line.
    fn mark_free(&mut self) {
        let mut from = 0;
        let mut breaks = false;
        for (i, t) in self.list.iter().enumerate() {
            if t.flags.content {
                if breaks || t.flags.breaks_before {
                    for sep in self.seps.get_mut(from..=i).into_iter().flatten() {
                        sep.free = true;
                    }
                }
                from = i + 1;
                breaks = t.flags.breaks_after;
            } else {
                breaks |= t.flags.breaks_before || t.flags.breaks_after;
            }
        }
        if breaks {
            for sep in self.seps.get_mut(from..).into_iter().flatten() {
                sep.free = true;
            }
        }
    }
}

struct Layout<'t> {
    tokens: &'t Tokens,
    /// Per start tag: the element holds something laid out on its own line.
    holds_line: Vec<bool>,
    /// Per token: columns up to the next place the line may break.
    chunk: Vec<usize>,
    /// Per start tag: the element's content starts and ends on lines of its
    /// own.
    broken: Vec<bool>,
}

impl<'t> Layout<'t> {
    fn new(tokens: &'t Tokens) -> Self {
        let list = &tokens.list;
        let mut own_lines = Vec::with_capacity(list.len() + 1);
        own_lines.push(0usize);
        for t in list {
            let last = own_lines.last().copied().unwrap_or(0);
            own_lines.push(last + usize::from(t.flags.own_line));
        }
        let holds_line = list
            .iter()
            .enumerate()
            .map(|(i, t)| match t.kind {
                Kind::Start { end } => {
                    let inner = own_lines.get(end).zip(own_lines.get(i + 1));
                    inner.is_some_and(|(e, s)| e > s)
                }
                Kind::End { .. } | Kind::Atom => false,
            })
            .collect();
        let mut chunk = vec![0; list.len()];
        let mut next = 0usize;
        for i in (0..list.len()).rev() {
            let breakable = tokens.seps.get(i + 1).is_none_or(|s| s.space || s.free);
            if breakable {
                next = 0;
            }
            let width = list.get(i).map_or(0, |t| t.width);
            next = next.saturating_add(width);
            if let Some(c) = chunk.get_mut(i) {
                *c = next;
            }
        }
        Layout {
            tokens,
            holds_line,
            chunk,
            broken: vec![false; list.len()],
        }
    }

    fn token(&self, i: usize) -> Option<&'t Token> {
        self.tokens.list.get(i)
    }

    /// Whether token `i` is laid out on a line of its own: a block, or an
    /// inline element holding one.
    fn own_line(&self, i: usize) -> bool {
        let Some(t) = self.token(i) else {
            return false;
        };
        let start = match t.kind {
            Kind::Start { .. } => i,
            Kind::End { start } => start,
            Kind::Atom => return t.flags.own_line,
        };
        t.flags.own_line || self.holds_line.get(start).copied().unwrap_or(false)
    }

    /// Whether the line breaks before token `i`, if whitespace there is free.
    fn wants_break(&self, i: usize) -> bool {
        let (Some(prev), Some(cur)) = (i.checked_sub(1).and_then(|p| self.token(p)), self.token(i))
        else {
            return false;
        };
        let is_broken = |start: usize| self.broken.get(start).copied().unwrap_or(false);
        match prev.kind {
            Kind::Start { .. } if is_broken(i - 1) => return true,
            Kind::End { .. } | Kind::Atom if self.own_line(i - 1) || prev.br => return true,
            _ => {}
        }
        match cur.kind {
            Kind::End { start } => is_broken(start),
            Kind::Start { .. } | Kind::Atom => self.own_line(i),
        }
    }

    /// The width of the element from start tag `start` to end tag `end` on
    /// one line, counted up to a bit past `limit`.
    fn flat_width(&self, start: usize, end: usize, limit: usize) -> usize {
        let mut width = 0usize;
        for i in start..=end {
            let (Some(t), Some(sep)) = (self.token(i), self.tokens.seps.get(i)) else {
                break;
            };
            width = width.saturating_add(t.width);
            let edge = i == start + 1 || i == end;
            if i > start && sep.space && !(sep.free && edge) {
                width = width.saturating_add(1);
            }
            if width > limit {
                break;
            }
        }
        width
    }

    /// Lay the tokens out into `out`. Returns whether the output ended at a
    /// `<plaintext>`, which nothing after it may follow.
    fn write(mut self, out: &mut String) -> bool {
        let mut col = 0usize;
        // The depth the current line is indented to.
        let mut line_depth = 0usize;
        // While an element is laid out on one line: its start and end tags.
        let mut flat: Option<(usize, usize)> = None;
        for (i, t) in self.tokens.list.iter().enumerate() {
            let sep = self.tokens.seps.get(i).copied().unwrap_or_default();
            if i > 0 {
                let chunk = self.chunk.get(i).copied().unwrap_or(0);
                // A block boundary starts a line indented to the token's
                // depth; text wrapped where it has a space keeps the indent.
                let newline = match flat {
                    Some(_) => None,
                    None if sep.free && self.wants_break(i) => Some(t.depth),
                    None if sep.space && col.saturating_add(1).saturating_add(chunk) > WIDTH => {
                        Some(line_depth)
                    }
                    None => None,
                };
                if let Some(depth) = newline {
                    line_depth = depth;
                    out.push('\n');
                    for _ in 0..depth.min(MAX_INDENT) {
                        out.push_str(INDENT);
                    }
                    col = depth.min(MAX_INDENT) * INDENT.len();
                } else {
                    // On one line, whitespace just inside the element's own
                    // tags goes.
                    let edge = flat.is_some_and(|(s, e)| i == s + 1 || i == e);
                    if sep.space && !(sep.free && edge) {
                        out.push(' ');
                        col += 1;
                    }
                }
            }
            if let (Kind::Start { end }, None) = (t.kind, flat) {
                if self.holds_line.get(i).copied().unwrap_or(false) {
                    self.mark_broken(i);
                } else if t.flags.own_line && end > i + 1 {
                    let limit = WIDTH.saturating_sub(col);
                    if self.flat_width(i, end, limit) <= limit {
                        flat = Some((i, end));
                    } else {
                        self.mark_broken(i);
                    }
                }
            }
            let text = self.tokens.buf.get(t.text.clone()).unwrap_or_default();
            out.push_str(text);
            col = match text.rfind('\n') {
                Some(nl) => text.get(nl + 1..).map_or(0, |rest| rest.chars().count()),
                None => col.saturating_add(t.width),
            };
            if flat.is_some_and(|(_, e)| e == i) {
                flat = None;
            }
            if self.tokens.plaintext == Some(i) {
                return true;
            }
        }
        false
    }

    fn mark_broken(&mut self, start: usize) {
        if let Some(b) = self.broken.get_mut(start) {
            *b = true;
        }
    }
}

fn start_tag(n: NodeRef<'_>, tag: &str) -> String {
    let mut s = format!("<{tag}");
    for (k, v) in n.attributes() {
        // `name="value"` even when empty, like `to_html` (`alt=""`, not `alt`).
        s.push(' ');
        s.push_str(k);
        s.push_str("=\"");
        s.push_str(&v.replace('&', "&amp;").replace('"', "&quot;"));
        s.push('"');
    }
    s.push('>');
    s
}

/// Whitespace that collapses: HTML's ASCII whitespace but form feed, which
/// CSS does not collapse. `&nbsp;` is kept as written.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// Elements written exactly as parsed: whitespace in them matters, or their
/// content is text read up to the end tag.
fn verbatim(tag: &str) -> bool {
    matches!(
        tag,
        "pre"
            | "listing"
            | "textarea"
            | "plaintext"
            | "xmp"
            | "script"
            | "style"
            | "title"
            | "iframe"
            | "noembed"
            | "noframes"
    )
}

/// An inline `style` that keeps whitespace (`white-space: pre`, `pre-wrap`,
/// `pre-line`, `break-spaces`, or `white-space-collapse: preserve`): the
/// element is written as parsed, like `<pre>`, since a browser shows its
/// spaces and line breaks.
fn keeps_space(n: NodeRef<'_>) -> bool {
    n.attr("style").is_some_and(|style| {
        let style = style.to_ascii_lowercase();
        style.contains("white-space")
            && (style.contains("pre")
                || style.contains("break-spaces")
                || style.contains("preserve"))
    })
}

fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Whether an attribute might hide the element from `to_text`: `hidden`, or
/// a `style` that could say `display: none` or `visibility: hidden`.
fn veiled(n: NodeRef<'_>) -> bool {
    n.attributes().any(|(k, v)| {
        k.eq_ignore_ascii_case("hidden")
            || (k.eq_ignore_ascii_case("style") && {
                let v = v.to_ascii_lowercase();
                v.contains("none") || v.contains("hidden")
            })
    })
}

/// A `<tr>` holding only cells: `to_text` separates its cells with tabs and
/// ends it with a line break, whatever whitespace is around them.
fn only_cells(tr: NodeRef<'_>) -> bool {
    tr.children().all(|c| match c.kind() {
        NodeKind::Element { tag } => matches!(tag, "td" | "th"),
        NodeKind::Text(t) => t.chars().all(is_space),
        NodeKind::Comment(_) | NodeKind::Doctype(_) => true,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Display {
    /// Never shown.
    Hidden,
    /// Flows with the text around it.
    Inline,
    /// Starts a new line, and the line after it.
    Block,
}

/// How `domq`'s `to_text` lays an element out: a copy of its table (which
/// also tells blocks from paragraphs, a blank line apart). `<option>` and
/// `<optgroup>` are inline here: in a `<select>`, `to_text` writes the
/// content of the option it shows inline, so whitespace around it shows.
/// (Outside one they are blocks; taking a block for inline only costs layout.)
fn display(tag: &str) -> Display {
    match tag {
        "head" | "title" | "script" | "style" | "template" | "noscript" | "noembed" | "iframe"
        | "object" | "svg" | "datalist" => Display::Hidden,
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre" | "ul" | "ol"
        | "menu" | "dl" | "table" | "hr" | "address" | "article" | "aside" | "body" | "caption"
        | "center" | "dd" | "details" | "dialog" | "div" | "dt" | "fieldset" | "figcaption"
        | "figure" | "footer" | "form" | "header" | "hgroup" | "html" | "legend" | "li"
        | "main" | "nav" | "search" | "section" | "summary" | "tbody" | "textarea" | "tfoot"
        | "thead" | "tr" => Display::Block,
        _ => Display::Inline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pretty(html: &str) -> String {
        let dom = domq::parse(html);
        let mut out = String::new();
        write(dom.roots(), &mut out);
        out
    }

    #[test]
    fn indents_nested_elements() {
        assert_eq!(
            pretty("<ul class=x><li>a<li><b>b</b> c</ul>"),
            "<ul class=\"x\">\n  <li>a</li>\n  <li><b>b</b> c</li>\n</ul>\n"
        );
    }

    #[test]
    fn indentation_is_capped() {
        let html = "<div>".repeat(100) + "x";
        let out = pretty(&html);
        let widest = out.lines().map(|l| l.len() - l.trim_start().len()).max();
        assert_eq!(widest, Some(MAX_INDENT * INDENT.len()));
    }

    #[test]
    fn keeps_pre_and_empty_and_void() {
        assert_eq!(
            pretty("<div><pre> a\n  b</pre><span></span><br></div>"),
            "<div>\n  <pre> a\n  b</pre>\n  <span></span><br>\n</div>\n"
        );
    }

    #[test]
    fn inline_content_stays_together() {
        // #153: no space appears between inline elements, or before a comma.
        assert_eq!(
            pretty("<div><span>a</span><span>b</span></div>"),
            "<div><span>a</span><span>b</span></div>\n"
        );
        // Hidden content in a line stays in it too.
        assert_eq!(
            pretty("<p>a<script>x</script>b<!--c-->d<span hidden=\"hidden\">e</span>f</p>"),
            "<p>a<script>x</script>b<!--c-->d<span hidden=\"hidden\">e</span>f</p>\n"
        );
    }

    #[test]
    fn long_lines_wrap_only_at_spaces() {
        let html = "<p>Hello <b>world</b>, this is a sentence that is long enough to exceed \
                    the eighty character inline limit<i>!</i></p>";
        assert_eq!(
            pretty(html),
            "<p>\n  Hello <b>world</b>, this is a sentence that is long enough to exceed the\n  \
             eighty character inline limit<i>!</i>\n</p>\n"
        );
        // A word longer than a line is not split.
        let long = "x".repeat(100);
        assert_eq!(pretty(&long), format!("{long}\n"));
    }

    #[test]
    fn head_children_and_table_cells_get_lines() {
        assert_eq!(
            pretty("<head><meta charset=utf-8><title> T </title><script>s()</script></head>"),
            "<head>\n  <meta charset=\"utf-8\">\n  <title> T </title>\n  <script>s()</script>\n</head>\n"
        );
        assert_eq!(
            pretty("<table><tr><td>a</td><td><b>b</b> c</td></tr></table>"),
            "<table>\n  <tr>\n    <td>a</td>\n    <td><b>b</b> c</td>\n  </tr>\n</table>\n"
        );
    }

    #[test]
    fn stray_cells_keep_their_whitespace() {
        // `to_text` holds back line breaks at the start of a cell outside a
        // row and drops those at its end: the space before `b` shows.
        let html = "<div>x<td><p>a</p> b</td>y</div>";
        assert_eq!(pretty(html), "<div>\n  x<td><p>a</p> b</td>y\n</div>\n");
        check(html);
    }

    #[test]
    fn plaintext_ends_the_output() {
        // Nothing after `<plaintext>` may be written: it would be its text.
        assert_eq!(pretty("<div><plaintext>x"), "<div><plaintext>x");
        assert_eq!(pretty("<plaintext>x"), "<plaintext>x");
        let once = pretty("<p>a</p><div><plaintext>x</div>y");
        assert_eq!(pretty(&once), once);
        assert!(!once.ends_with('\n'), "{once:?}");
    }

    #[test]
    fn white_space_pre_styles_are_kept_as_written() {
        for html in [
            "<span style=\"white-space: pre\">a  b</span>",
            "<div style=\"WHITE-SPACE:pre-wrap\">a\n  b</div>",
            "<p style=\"white-space-collapse: preserve\">a   b</p>",
        ] {
            assert_eq!(pretty(html), format!("{html}\n"));
        }
        // Without such a style, spaces still collapse.
        assert_eq!(pretty("<span>a  b</span>"), "<span>a b</span>\n");
    }

    #[test]
    fn verbatim_elements_are_kept_byte_for_byte() {
        let html = "<div>a <pre>\n\n  x  </pre><textarea>\n t </textarea>\
                    <xmp> <b> </xmp><listing>\n\nl</listing></div>";
        let out = pretty(html);
        for tag in ["pre", "textarea", "xmp", "listing"] {
            let original = domq::parse(html).find_by_tag(tag).next().unwrap().to_html();
            assert!(out.contains(&original), "{tag}: {out}");
        }
        check(html);
    }

    /// The tree, minus what pretty-printing may change: whitespace-only text
    /// and runs of whitespace in text. Verbatim elements are compared as
    /// written. Adjacent text nodes (split by a dropped stray end tag) are
    /// one: written out, they parse as one.
    fn shape(dom: &domq::Dom) -> Vec<String> {
        fn flush(text: &mut String, out: &mut Vec<String>) {
            let words: Vec<_> = text.split(is_space).filter(|w| !w.is_empty()).collect();
            if !words.is_empty() {
                out.push(words.join(" "));
            }
            text.clear();
        }
        let mut out = Vec::new();
        let mut text = String::new();
        let mut stack: Vec<(NodeRef<'_>, bool)> = dom.roots().map(|n| (n, true)).collect();
        stack.reverse();
        while let Some((n, enter)) = stack.pop() {
            if let NodeKind::Text(t) = n.kind() {
                text.push_str(t);
                continue;
            }
            flush(&mut text, &mut out);
            match n.kind() {
                NodeKind::Element { tag } if enter && !verbatim(tag) && !keeps_space(n) => {
                    let attrs: Vec<_> = n.attributes().collect();
                    out.push(format!("<{tag} {attrs:?}>"));
                    stack.push((n, false));
                    let mut child = n.last_child();
                    while let Some(c) = child {
                        stack.push((c, true));
                        child = c.prev_sibling();
                    }
                }
                NodeKind::Element { tag } if enter => out.push(format!("{tag}: {}", n.to_html())),
                NodeKind::Element { tag } => out.push(format!("</{tag}>")),
                NodeKind::Text(_) | NodeKind::Comment(_) | NodeKind::Doctype(_) => {
                    out.push(n.to_html());
                }
            }
        }
        flush(&mut text, &mut out);
        out
    }

    /// Pretty-printing `html` keeps its text and its tree, and doing it again
    /// changes nothing.
    fn check(html: &str) {
        let dom = domq::parse(html);
        let out = pretty(html);
        let again = domq::parse(&out);
        assert_eq!(again.to_text(), dom.to_text(), "text of {html:?}:\n{out}");
        assert_eq!(shape(&again), shape(&dom), "tree of {html:?}:\n{out}");
        assert_eq!(pretty(&out), out, "pretty again {html:?}");
        // So does each element on its own, as `domq -p <selector>` prints it.
        for n in dom.nodes().filter(|n| n.is_element()).take(20) {
            let plain = domq::parse(&n.to_html());
            let mut one = String::new();
            write([n], &mut one);
            let again = domq::parse(&one);
            assert_eq!(
                again.to_text(),
                plain.to_text(),
                "text of {n:?} in {html:?}:\n{one}"
            );
            assert_eq!(
                shape(&again),
                shape(&plain),
                "tree of {n:?} in {html:?}:\n{one}"
            );
        }
    }

    /// xorshift64: a fixed sequence of pseudo-random numbers.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }

        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.below(items.len())]
        }
    }

    /// Tag soup: random nesting (and mis-nesting) of blocks, inline
    /// elements, table parts, hidden and verbatim elements, text with and
    /// without whitespace at its edges, and comments.
    fn soup(rng: &mut Rng) -> String {
        const TAGS: &[&str] = &[
            "div",
            "p",
            "span",
            "b",
            "i",
            "a",
            "em",
            "ul",
            "ol",
            "li",
            "table",
            "tbody",
            "tr",
            "td",
            "th",
            "h1",
            "section",
            "blockquote",
            "select",
            "option",
            "label",
            "template",
            "noscript",
            "svg",
            "head",
            "body",
            "html",
            "code",
            "dl",
            "dt",
            "dd",
            "details",
            "summary",
            "nav",
            "font",
            "object",
            "button",
            "caption",
            "form",
        ];
        // Table cells are where `to_text` is subtle: half the soups are
        // mostly tables.
        const TABLES: &[&str] = &[
            "div", "p", "span", "b", "table", "tbody", "tr", "td", "th", "tr", "td", "th", "td",
            "li", "ul", "noscript", "template", "head",
        ];
        const ATTRS: &[&str] = &[
            "",
            "",
            "",
            " class=x",
            " hidden",
            " style='display: none'",
            " style='color:red'",
            " href='a&amp;b'",
            " title='q\"'",
        ];
        const ATOMS: &[&str] = &[
            "<br>",
            "<hr>",
            "<img src=x>",
            "<input>",
            "<wbr>",
            "<meta charset=x>",
            "<br hidden>",
            "<link rel=x>",
            "<!--c-->",
            "<!doctype html>",
            "<pre>\n a  b\n</pre>",
            "<pre>x</pre>",
            "<textarea> t\n t </textarea>",
            "<script> if (a<b) {} </script>",
            "<style> p { } </style>",
            "<xmp> <b> </xmp>",
            "<title> T  t </title>",
            "<listing>\nl  l</listing>",
            "<iframe> f </iframe>",
        ];
        const TEXTS: &[&str] = &[
            "a",
            "b c",
            " ",
            "  d ",
            "\n",
            "e\n  f",
            "&amp;",
            "&nbsp;",
            "x&nbsp;",
            "\t",
            "g,",
            "!",
            " h",
            "i ",
            "\u{c}",
            "lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor",
        ];
        let tags = if rng.below(2) == 0 { TAGS } else { TABLES };
        let mut html = String::new();
        let mut open: Vec<&str> = Vec::new();
        for _ in 0..1 + rng.below(40) {
            match rng.below(12) {
                0..=3 => {
                    let tag = rng.pick(tags);
                    html += &format!("<{tag}{}>", rng.pick(ATTRS));
                    open.push(tag);
                }
                4 | 5 => {
                    let tag = match rng.below(4) {
                        0 => rng.pick(tags),
                        _ => open.pop().unwrap_or("div"),
                    };
                    html += &format!("</{tag}>");
                }
                6..=9 => html += rng.pick(TEXTS),
                _ => html += rng.pick(ATOMS),
            }
        }
        html
    }

    #[test]
    fn keeps_text_and_tree_of_generated_documents() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut unstable = 0;
        for _ in 0..2000 {
            let html = soup(&mut rng);
            // Some soups parse to a tree that `to_html` cannot write back:
            // its output parses to another tree, with or without `-p`.
            let plain = domq::parse(&html).to_html();
            if domq::parse(&plain).to_html() != plain {
                unstable += 1;
                continue;
            }
            check(&html);
        }
        assert!(unstable < 200, "{unstable} soups don't round-trip");
    }

    #[test]
    fn keeps_text_and_tree_of_sample_pages() {
        // The repository's sample pages (skipped outside the repository).
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/pages"
        ))];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for path in entries.map(|e| e.unwrap().path()) {
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "html") {
                    check(&std::fs::read_to_string(&path).unwrap());
                }
            }
        }
    }
}
