//! Input budgets: [`ParseOptions`] and the parse behind [`crate::parse_with`].
//!
//! The limits are kept by a [`Sink`] that wraps the one [`crate::parse`]
//! uses ([`DomSink`]), so the tree builder and its recovery rules are the
//! same code, and `parse` itself — the one the wasm build ships — carries no
//! budget checks at all.
//!
//! An element past the depth or node budget is still pushed on the open
//! elements stack, as a "skipped" one: its end tag finds it (and the
//! elements around it close where they would have), but no node is built
//! for it or for anything inside it. So what is left out is whole subtrees,
//! never just the tags around their content: the text of a `<script>`, or of
//! an element with `hidden`, never turns into text of its parent.

use alloc::borrow::Cow;

use crate::builder::{DomSink, Sink, TreeBuilder};
use crate::entities::Problem;
use crate::node::{NodeId, Span};
use crate::tags::Tag;
use crate::token::Token;
use crate::tokenizer::Tokenizer;
use crate::tree::Dom;

/// Limits for [`parse_with`](crate::parse_with): how much of the input it
/// reads, how many nodes it builds and how deep elements nest. A parse that
/// hits one still returns a well-formed tree of what fits, and says so with
/// [`Dom::truncated`].
///
/// Parsing is linear, but a server or a crawler that parses pages it did not
/// write still wants a hard ceiling on the memory one page can take (as
/// Readability's `maxElemsToParse` or lol_html's `MemorySettings` give).
/// Every limit is off by default: [`ParseOptions::new`] parses like
/// [`parse`](crate::parse). Set the ones you need with the setters, which
/// can be chained, also in a `const`:
///
/// ```
/// use domq::ParseOptions;
///
/// const LIMITS: ParseOptions = ParseOptions::new()
///     .max_input_bytes(10 << 20)
///     .max_nodes(1_000_000)
///     .max_depth(512);
///
/// let dom = domq::parse_with("<ul><li>a<li>b</ul>", &LIMITS);
/// assert_eq!(dom.find_by_tag("li").count(), 2);
/// assert!(!dom.truncated());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ParseOptions {
    /// Parse at most this many bytes of the input, cut back to a character
    /// boundary; the rest is not looked at. Elements still open at the cut
    /// end there, as at the end of any input.
    pub max_input_bytes: usize,
    /// Build at most this many nodes (elements, text, comments and
    /// doctypes). Parsing stops at the first token that would add one more;
    /// end tags right after that still close their elements.
    pub max_nodes: usize,
    /// Nest elements at most this deep (an element at the top level is at
    /// depth 1). An element that would be deeper is left out with everything
    /// in it, and parsing goes on after its end tag. `0` leaves out every
    /// element, keeping top-level text only.
    pub max_depth: usize,
}

impl ParseOptions {
    /// No limits: [`parse_with`](crate::parse_with) then builds the same tree
    /// as [`parse`](crate::parse).
    ///
    /// ```
    /// use domq::ParseOptions;
    ///
    /// let html = "<p>One<p>Two <b>three</b>";
    /// let dom = domq::parse_with(html, &ParseOptions::new());
    /// assert_eq!(dom.to_html(), domq::parse(html).to_html());
    /// assert_eq!(ParseOptions::new(), ParseOptions::default());
    /// ```
    pub const fn new() -> Self {
        ParseOptions {
            max_input_bytes: usize::MAX,
            max_nodes: usize::MAX,
            max_depth: usize::MAX,
        }
    }

    /// Set [`max_input_bytes`](ParseOptions::max_input_bytes): parse only
    /// that much of the input.
    ///
    /// ```
    /// use domq::ParseOptions;
    ///
    /// // 6 bytes would cut "é" (2 bytes) in half, so 5 are parsed.
    /// let dom = domq::parse_with("<p>caé</p>", &ParseOptions::new().max_input_bytes(6));
    /// assert_eq!(dom.to_html(), "<p>ca</p>");
    /// assert!(dom.truncated());
    /// ```
    pub const fn max_input_bytes(mut self, bytes: usize) -> Self {
        self.max_input_bytes = bytes;
        self
    }

    /// Set [`max_nodes`](ParseOptions::max_nodes): build at most that many
    /// nodes.
    ///
    /// ```
    /// use domq::ParseOptions;
    ///
    /// let dom = domq::parse_with("<ul><li>a<li>b<li>c</ul>", &ParseOptions::new().max_nodes(3));
    /// // <ul>, <li>, "a": the second <li> would be the fourth node.
    /// assert_eq!(dom.len(), 3);
    /// assert_eq!(dom.to_html(), "<ul><li>a</li></ul>");
    /// assert!(dom.truncated());
    /// ```
    pub const fn max_nodes(mut self, nodes: usize) -> Self {
        self.max_nodes = nodes;
        self
    }

    /// Set [`max_depth`](ParseOptions::max_depth): nest elements at most
    /// that deep.
    ///
    /// ```
    /// use domq::ParseOptions;
    ///
    /// let html = "<div><div><div hidden>secret</div>kept</div></div><p>after</p>";
    /// let dom = domq::parse_with(html, &ParseOptions::new().max_depth(2));
    /// // The third <div> is left out, with its text; the rest is all there.
    /// assert_eq!(dom.to_html(), "<div><div>kept</div></div><p>after</p>");
    /// assert!(dom.truncated());
    /// ```
    pub const fn max_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth;
        self
    }
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse `src` within `options` (see [`crate::parse_with`]).
pub(crate) fn parse_document(src: &str, options: &ParseOptions) -> Dom {
    let cut = floor_char_boundary(src, options.max_input_bytes);
    let cut_short = cut < src.len();
    let src = src.get(..cut).unwrap_or_default();
    let mut tk = Tokenizer::new(src);
    let sink = BudgetSink::new(src.len(), options);
    let mut builder = TreeBuilder::new(sink, src);
    // Where the parse stopped: the end of what was read, unless the node
    // budget ran out first.
    let mut end = src.len();
    while let Some((tok, pos)) = tk.next_token() {
        // A full arena still takes end tags, which only close elements (the
        // sink leaves out the `<p>` a stray `</p>` would add).
        if builder.sink.full() && !matches!(tok, Token::EndTag { .. }) {
            builder.sink.truncated = true;
            end = pos;
            break;
        }
        let token_end = tk.offset();
        builder.token(tok, tk.tag(), tk.attrs(), pos, token_end);
    }
    if end < src.len() {
        // Diagnostics of the token that was not used are not about the tree.
        tk.errors.retain(|e| e.position < end);
    }
    builder.finish(end, &mut tk.errors);
    let mut dom = builder.sink.inner.dom;
    dom.truncated = builder.sink.truncated || cut_short;
    dom.errors = builder.errors;
    dom.release_spare_capacity();
    dom
}

/// The largest index at most `max` that is a character boundary of `s`.
fn floor_char_boundary(s: &str, max: usize) -> usize {
    if max >= s.len() {
        return s.len();
    }
    (0..=max)
        .rev()
        .find(|&i| s.is_char_boundary(i))
        .unwrap_or(0)
}

/// An open element under the [`BudgetSink`].
pub(crate) enum Budgeted<'a> {
    /// An element in the tree, with its depth (1 at the top level).
    Built((NodeId, Span), usize),
    /// An element left out (past the depth or node budget): tracked, so that
    /// its end tag finds it, but not in the tree, and neither is anything
    /// inside it.
    Skipped(Cow<'a, str>),
}

/// The [`Sink`] behind [`crate::parse_with`]: a [`DomSink`] that leaves out
/// what does not fit the budget.
pub(crate) struct BudgetSink {
    inner: DomSink,
    max_nodes: usize,
    max_depth: usize,
    /// Something was left out.
    truncated: bool,
}

impl BudgetSink {
    fn new(src_len: usize, options: &ParseOptions) -> Self {
        // `Dom::with_capacity` reserves the arena for dense markup, about a
        // node per 13 bytes: no more than the node budget.
        let reserve = src_len.min(options.max_nodes.saturating_mul(13));
        BudgetSink {
            inner: DomSink::reserving(src_len, reserve),
            max_nodes: options.max_nodes,
            max_depth: options.max_depth,
            truncated: false,
        }
    }

    /// Whether the arena holds as many nodes as the budget allows.
    #[inline]
    fn full(&self) -> bool {
        self.inner.dom.nodes.len() >= self.max_nodes
    }

    /// Where a new node inside `parent` goes: the parent's node (`None` at
    /// the top level) and, for an `element`, its depth. `None` when it is
    /// left out — inside a skipped element, too deep or over the node
    /// budget — which marks the document truncated.
    fn place<'p>(
        &mut self,
        parent: Option<&'p Budgeted<'_>>,
        element: bool,
    ) -> Option<(Option<&'p (NodeId, Span)>, usize)> {
        let placed = match parent {
            None => Some((None, 1)),
            Some(Budgeted::Built(open, depth)) => Some((Some(open), depth.saturating_add(1))),
            Some(Budgeted::Skipped(_)) => None,
        }
        .filter(|&(_, depth)| (!element || depth <= self.max_depth) && !self.full());
        self.truncated |= placed.is_none();
        placed
    }
}

impl<'a> Sink<'a> for BudgetSink {
    type Open = Budgeted<'a>;

    #[inline]
    fn name<'s>(&'s self, open: &'s Budgeted<'a>) -> &'s str {
        match open {
            Budgeted::Built(open, _) => self.inner.name(open),
            Budgeted::Skipped(name) => name,
        }
    }

    #[inline]
    fn attr(&mut self, name: &'a str, value: &'a str) -> Option<Problem> {
        self.inner.attr(name, value)
    }

    fn start(
        &mut self,
        parent: Option<&Budgeted<'a>>,
        name: Cow<'a, str>,
        tag: Tag,
        attrs: usize,
        start: usize,
        end: usize,
    ) -> Budgeted<'a> {
        match self.place(parent, true) {
            Some((parent, depth)) => Budgeted::Built(
                self.inner.start(parent, name, tag, attrs, start, end),
                depth,
            ),
            None => {
                // Its attributes, the last `attrs` in the arena, are nobody's.
                let arena = &mut self.inner.dom.attrs;
                arena.truncate(arena.len().saturating_sub(attrs));
                Budgeted::Skipped(name)
            }
        }
    }

    #[inline]
    fn end(&mut self, open: Budgeted<'a>, start: usize, end: usize, implied: bool) {
        if let Budgeted::Built(open, _) = open {
            self.inner.end(open, start, end, implied);
        }
    }

    fn text(
        &mut self,
        parent: Option<&Budgeted<'a>>,
        text: &'a str,
        decode: bool,
        start: usize,
        end: usize,
    ) -> Option<Problem> {
        let (parent, _) = self.place(parent, false)?;
        self.inner.text(parent, text, decode, start, end)
    }

    fn comment(&mut self, parent: Option<&Budgeted<'a>>, text: &'a str, start: usize, end: usize) {
        if let Some((parent, _)) = self.place(parent, false) {
            self.inner.comment(parent, text, start, end);
        }
    }

    fn doctype(&mut self, parent: Option<&Budgeted<'a>>, text: &'a str, start: usize, end: usize) {
        if let Some((parent, _)) = self.place(parent, false) {
            self.inner.doctype(parent, text, start, end);
        }
    }
}
