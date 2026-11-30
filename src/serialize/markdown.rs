//! HTML → Markdown (CommonMark, plus GFM tables and strikethrough), behind the
//! `markdown` feature.
//!
//! One iterative pass over the tree (`walk`). Inline content collects in a line
//! buffer — whitespace collapsed, Markdown punctuation escaped, emphasis and
//! link markers opened lazily so empty spans vanish — and is written out at each
//! block boundary behind the prefixes of the open containers (`> ` for quotes,
//! a list marker or its continuation indent). Containers nested deeper than
//! [`MAX_NEST`] are flattened rather than indented further, which bounds the
//! per-line work and the output size; their content is still emitted.
//!
//! Closing markers and code spans are held back until the next write, so
//! adjacent identical spans merge (`<b>a</b><b>b</b>` → `**ab**`, not the
//! misparsed `**a****b**`). Adjacent lists of the same kind alternate markers
//! (`-`/`*`, `.`/`)`) so they stay separate lists.
//!
//! Known limitation: CommonMark's flanking rules mean emphasis does not render
//! when a marker sits between punctuation inside and a letter outside, e.g.
//! `<b>Note:</b>Text` → `**Note:**Text`. The text is still exact; only the
//! styling is lost. There is no pure-Markdown spelling of it that keeps the
//! text unchanged.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString as _};
use alloc::vec::Vec;
use core::mem;

use super::{is_space, push_verbatim, shown_option, skip_newline, walk, without_soft_hyphens};
use crate::extract::table::{MAX_SPAN, SPAN_CELLS, SPAN_FACTOR, span};
use crate::node::{NodeId, NodeKind};
use crate::tags::{self, Display};
use crate::tree::{Dom, NodeRef};
use crate::url::strip_tracking;

/// Quotes and list items nested deeper than this are not indented further.
const MAX_NEST: usize = 32;

/// Tables wider than this are not padded to a rectangle (GFM fills in the
/// missing cells), so a ragged table cannot blow up the output quadratically.
const MAX_PAD: usize = 64;

/// CommonMark list numbers have at most nine digits and are never negative
/// (`-3.` would read as a bullet), so numbers are clamped to `0..=MAX_NUMBER`.
const MAX_NUMBER: i64 = 999_999_999;

/// How hyperlinks are formatted in Markdown.
///
/// ```
/// use domq::{LinkStyle, MarkdownOptions};
///
/// let dom = domq::parse("<p><a href='/a'>A</a></p>");
/// let opts = MarkdownOptions::new().link_style(LinkStyle::Footer);
/// assert_eq!(dom.to_markdown_with(&opts), "A [1]\n\n### Links\n\n1. [A](/a)");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum LinkStyle {
    /// Standard CommonMark inline links: `[text](url)` or `[text](url "title")`.
    #[default]
    Inline,
    /// CommonMark reference-style links: `[text][1]` inline, with `[1]: url`
    /// definitions collected at the end of the document.
    Reference,
    /// Summary links footer: `text [1]` inline, with an ordered `### Links`
    /// list at the end of the document that gives each number its link
    /// (`1. [text](url)`). The number is a plain citation, not a Markdown
    /// reference.
    Footer,
}

/// How images are formatted in Markdown.
///
/// ```
/// use domq::{ImageStyle, MarkdownOptions};
///
/// let dom = domq::parse("<p>See <img src='/i.png' alt='a chart'></p>");
/// let opts = MarkdownOptions::new().image_style(ImageStyle::AltOnly);
/// assert_eq!(dom.to_markdown_with(&opts), "See a chart");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ImageStyle {
    /// Standard CommonMark images: `![alt](url)` or `![alt](url "title")`.
    #[default]
    Keep,
    /// Only emit the image's `alt` text as plain text.
    AltOnly,
    /// Omit images entirely.
    Drop,
}

/// How headings are written in Markdown.
///
/// ```
/// use domq::{HeadingStyle, MarkdownOptions};
///
/// let dom = domq::parse("<h1>Title</h1><h2>Part</h2><h3>Section</h3>");
/// let opts = MarkdownOptions::new().heading_style(HeadingStyle::Setext);
/// assert_eq!(dom.to_markdown_with(&opts), "Title\n=====\n\nPart\n----\n\n### Section");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HeadingStyle {
    /// ATX headings: `# Title`, `## Part`, … `###### Level 6`.
    #[default]
    Atx,
    /// Setext headings: the text underlined with `=` (level 1) or `-`
    /// (level 2). Levels 3 to 6, which setext cannot write, and a heading
    /// whose text has a `|` (which could read as a table), stay ATX.
    Setext,
}

/// Configuration options for Markdown conversion, built with
/// [`MarkdownOptions::new`] and its setters (more options may be added, so the
/// struct cannot be built with a literal).
///
/// ```
/// use domq::{ImageStyle, LinkStyle, MarkdownOptions};
///
/// let opts = MarkdownOptions::new()
///     .link_style(LinkStyle::Reference)
///     .image_style(ImageStyle::Drop)
///     .drop_data_uris(true)
///     .base_url("https://example.com/docs/");
/// let dom = domq::parse("<p><a href='intro'>Intro</a><img src='x.png'></p>");
/// assert_eq!(
///     dom.to_markdown_with(&opts),
///     "[Intro][1]\n\n[1]: https://example.com/docs/intro",
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkdownOptions {
    /// How hyperlinks are formatted.
    pub link_style: LinkStyle,
    /// How images are formatted.
    pub image_style: ImageStyle,
    /// Whether to drop `data:` URIs from links and images.
    pub drop_data_uris: bool,
    /// Base URL to resolve relative `href` and `src` attributes against.
    pub base_url: Option<String>,
    /// Leave out the links and URL parts that cost a model tokens without
    /// telling it anything; see [`MarkdownOptions::minimal`]. On in
    /// [`MarkdownOptions::llm`].
    pub minimal: bool,
    /// How headings are written: [`HeadingStyle::Atx`] (the default) or
    /// [`HeadingStyle::Setext`].
    pub heading_style: HeadingStyle,
    /// The bullet of unordered list items: `-` (the default), `*` or `+`;
    /// any other character reads as `-`. See [`MarkdownOptions::bullet`].
    pub bullet: char,
    /// The emphasis marker: `*` (the default: `*em*`, `**strong**`) or `_`
    /// (`_em_`, `__strong__`); any other character reads as `*`. See
    /// [`MarkdownOptions::emphasis`].
    pub emphasis: char,
    /// The fence of code blocks: `` ` `` (the default) or `~`; any other
    /// character reads as `` ` ``.
    pub fence: char,
    /// Elements written as raw HTML, by tag name; see
    /// [`MarkdownOptions::keep_tags`].
    pub keep_tags: Vec<String>,
    /// Elements left out with their content, by tag name; see
    /// [`MarkdownOptions::skip_tags`].
    pub skip_tags: Vec<String>,
    /// Wrap paragraphs at this many characters; see
    /// [`MarkdownOptions::wrap`]. `None` (the default) does not wrap.
    pub wrap: Option<usize>,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            link_style: LinkStyle::Inline,
            image_style: ImageStyle::Keep,
            drop_data_uris: false,
            base_url: None,
            minimal: false,
            heading_style: HeadingStyle::Atx,
            bullet: '-',
            emphasis: '*',
            fence: '`',
            keep_tags: Vec::new(),
            skip_tags: Vec::new(),
            wrap: None,
        }
    }
}

impl MarkdownOptions {
    /// Default options: inline links, images kept, `data:` URIs kept, no
    /// base URL.
    ///
    /// ```
    /// let dom = domq::parse("<p>a</p><p>b</p>");
    /// assert_eq!(dom.to_markdown_with(&domq::MarkdownOptions::new()), dom.to_markdown());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Options for Markdown that goes into a prompt: [`minimal`] links,
    /// images as their alt text ([`ImageStyle::AltOnly`]) and no `data:`
    /// URIs. Links stay inline; the setters change any of it (say,
    /// `.link_style(LinkStyle::Footer)` to move the URLs out of the text, or
    /// `.image_style(ImageStyle::Keep)` for a model that reads images).
    ///
    /// Use it with [`Dom::main_content`] to leave out navigation and
    /// footers too, and [`estimated_tokens`](crate::estimated_tokens) to
    /// budget the result.
    ///
    /// [`minimal`]: MarkdownOptions::minimal
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse(
    ///     "<h2 id=intro>Intro<a href='#intro'>¶</a></h2>\
    ///      <p><a href='https://example.com/?utm_source=x'>Example</a> \
    ///      <img src='chart.png' alt='A chart'><a href='/feed'></a></p>",
    /// );
    /// assert_eq!(
    ///     dom.to_markdown_with(&MarkdownOptions::llm()),
    ///     "## Intro\n\n[Example](https://example.com/) A chart",
    /// );
    /// ```
    pub fn llm() -> Self {
        Self::new()
            .image_style(ImageStyle::AltOnly)
            .drop_data_uris(true)
            .minimal(true)
    }

    /// Set the link style.
    pub fn link_style(mut self, style: LinkStyle) -> Self {
        self.link_style = style;
        self
    }

    /// Set the image style.
    pub fn image_style(mut self, style: ImageStyle) -> Self {
        self.image_style = style;
        self
    }

    /// Whether to drop `data:` URIs from links and images (the link text and
    /// image alt text stay).
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<p><img src='data:image/png;base64,AAAA' alt='dot'></p>");
    /// let opts = MarkdownOptions::new().drop_data_uris(true);
    /// assert_eq!(dom.to_markdown_with(&opts), "dot");
    /// ```
    pub fn drop_data_uris(mut self, drop: bool) -> Self {
        self.drop_data_uris = drop;
        self
    }

    /// Resolve relative `href` and `src` values against this base URL (the
    /// document's `<base href>` applies on top, as in a browser).
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<a href='b'>B</a>");
    /// let opts = MarkdownOptions::new().base_url("https://example.com/a/");
    /// assert_eq!(dom.to_markdown_with(&opts), "[B](https://example.com/a/b)");
    /// ```
    pub fn base_url(mut self, base: impl Into<String>) -> Self {
        self.base_url = Some(base.into());
        self
    }

    /// Leave out the links and URL parts that cost a model tokens without
    /// telling it anything:
    ///
    /// - **Empty links** (no text, and no image with alt text) are dropped,
    ///   where they would otherwise show their URL.
    /// - **Links within the page** — `href="#…"`, or the page's own URL
    ///   with a fragment, which a relative `#…` becomes once resolved — are
    ///   written as their text. In a heading, one whose text has no letter
    ///   or digit (a `#`, `¶` or `§` permalink, an icon) is dropped with its
    ///   text. So are `javascript:` links.
    /// - **Redundant links**, whose text is their URL (but for the scheme,
    ///   a trailing `/` and ASCII case), are written as the text alone.
    /// - **Tracking parameters** are removed from link and image URLs:
    ///   `utm_*` campaign tags and the click IDs of Google, Meta and
    ///   Microsoft ads (`gclid`, `dclid`, `gbraid`, `wbraid`, `fbclid`,
    ///   `msclkid`), the list [`Dom::strip_tracking_params`] uses.
    /// - **SVG images** (`.svg`, `data:image/svg+xml`), icons and logos as a
    ///   rule, are written as their alt text.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse(
    ///     "<h2 id=a><a href='#a'>#</a>Setup</h2>\
    ///      <p>See <a href='#install'>installing</a>, \
    ///      <a href='https://example.com/'>example.com</a>, \
    ///      <a href='/x?id=1&amp;utm_medium=email&amp;fbclid=abc#top'>this</a>\
    ///      <a href='/rss'><img src='rss.svg' alt=''></a> \
    ///      and <img src='logo.svg' alt='the logo'>.</p>",
    /// );
    /// let opts = MarkdownOptions::new().minimal(true);
    /// assert_eq!(
    ///     dom.to_markdown_with(&opts),
    ///     "## Setup\n\nSee installing, example.com, [this](/x?id=1#top) and the logo.",
    /// );
    /// ```
    pub fn minimal(mut self, on: bool) -> Self {
        self.minimal = on;
        self
    }

    /// Set the heading style; see [`HeadingStyle`].
    pub fn heading_style(mut self, style: HeadingStyle) -> Self {
        self.heading_style = style;
        self
    }

    /// The bullet of unordered list items: `-` (the default), `*` or `+`
    /// (any other character reads as `-`). A list right after another one
    /// uses `-` instead (or `*` after a `-` list), so the two stay separate
    /// lists.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<ul><li>a<li>b</ul><ul><li>c</ul>");
    /// let opts = MarkdownOptions::new().bullet('+');
    /// assert_eq!(dom.to_markdown_with(&opts), "+ a\n+ b\n\n- c");
    /// ```
    pub fn bullet(mut self, bullet: char) -> Self {
        self.bullet = bullet;
        self
    }

    /// The emphasis marker: `*` (the default) or `_` (any other character
    /// reads as `*`). `_` cannot mark emphasis inside a word in CommonMark,
    /// so there (`a<em>b</em>c`, or two spans run together) its markers
    /// read as literal underscores; the text is unchanged.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<p><em>Some</em> <strong>bold</strong> words</p>");
    /// let opts = MarkdownOptions::new().emphasis('_');
    /// assert_eq!(dom.to_markdown_with(&opts), "_Some_ __bold__ words");
    /// ```
    pub fn emphasis(mut self, marker: char) -> Self {
        self.emphasis = marker;
        self
    }

    /// The fence of code blocks: `` ` `` (the default) or `~` (any other
    /// character reads as `` ` ``). It is made longer than any run of the
    /// same character in the code.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<pre><code class=language-sh>echo ~~~</code></pre>");
    /// let opts = MarkdownOptions::new().fence('~');
    /// assert_eq!(dom.to_markdown_with(&opts), "~~~~sh\necho ~~~\n~~~~");
    /// ```
    pub fn fence(mut self, fence: char) -> Self {
        self.fence = fence;
        self
    }

    /// Write these elements (by tag name, ASCII case-insensitively) as raw
    /// HTML, which CommonMark passes through: say `sup`, `sub`, `kbd` or
    /// `video`. An inline element stays in its line (with its line breaks
    /// as spaces); any other is an HTML block of its own, without blank
    /// lines (which would end it), except a `<pre>`, `<textarea>`,
    /// `<script>` or `<style>`, which keeps them. Elements hidden by default
    /// (`<iframe>`, `<svg>`, …) can be kept too; those with a `hidden`
    /// attribute or an inline `display: none` still are not. Inside a code
    /// block, elements are its text, as usual.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<p>E = mc<sup>2</sup></p><video src=v.mp4\n controls></video>");
    /// let opts = MarkdownOptions::new().keep_tags(["sup", "VIDEO"]);
    /// assert_eq!(
    ///     dom.to_markdown_with(&opts),
    ///     "E = mc<sup>2</sup>\n\n<video src=\"v.mp4\" controls=\"\"></video>",
    /// );
    /// ```
    pub fn keep_tags<I>(mut self, tags: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.keep_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Leave these elements (by tag name, ASCII case-insensitively) out,
    /// with everything in them: say `nav`, `aside` or `figure`. Skipping
    /// wins over [`keep_tags`](MarkdownOptions::keep_tags).
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse("<nav><a href=/>Home</a></nav><p>Text<aside>Ad</aside></p>");
    /// let opts = MarkdownOptions::new().skip_tags(["nav", "aside"]);
    /// assert_eq!(dom.to_markdown_with(&opts), "Text");
    /// ```
    pub fn skip_tags<I>(mut self, tags: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.skip_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Wrap paragraphs at `width` characters, breaking at spaces between
    /// words (0 turns wrapping off). The breaks are soft, so the Markdown
    /// renders the same; a line goes on past the width where breaking would
    /// change it: inside a link's text, before a word that would start a
    /// block (escaped as usual), and for a word longer than the width.
    /// Headings, table rows and code blocks are never wrapped. Characters
    /// are counted, with the line's quote and list indentation.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse(
    ///     "<p>Some <b>bold</b> words in a paragraph, then - a dash.</p>\
    ///      <ul><li>A list item that goes on</ul>",
    /// );
    /// let opts = MarkdownOptions::new().wrap(16);
    /// assert_eq!(
    ///     dom.to_markdown_with(&opts),
    ///     "Some **bold**\nwords in a\nparagraph, then\n\\- a dash.\n\n- A list item\n  that goes on",
    /// );
    /// ```
    pub fn wrap(mut self, width: usize) -> Self {
        self.wrap = (width > 0).then_some(width);
        self
    }
}

static DEFAULT_OPTIONS: MarkdownOptions = MarkdownOptions {
    link_style: LinkStyle::Inline,
    image_style: ImageStyle::Keep,
    drop_data_uris: false,
    base_url: None,
    minimal: false,
    heading_style: HeadingStyle::Atx,
    bullet: '-',
    emphasis: '*',
    fence: '`',
    keep_tags: Vec::new(),
    skip_tags: Vec::new(),
    wrap: None,
};

impl Dom {
    /// Convert the document to Markdown with custom options; see [`MarkdownOptions`].
    ///
    /// ```
    /// use domq::{LinkStyle, MarkdownOptions};
    ///
    /// let dom = domq::parse("<p><a href='https://example.com'>Link</a></p>");
    /// let opts = MarkdownOptions::default().link_style(LinkStyle::Reference);
    /// assert_eq!(dom.to_markdown_with(&opts), "[Link][1]\n\n[1]: https://example.com");
    /// ```
    pub fn to_markdown_with(&self, options: &MarkdownOptions) -> String {
        self.markdown(options, Styled::new(self, options))
    }

    fn markdown<'a, H: Hooks<'a>>(&'a self, options: &'a MarkdownOptions, hooks: H) -> String {
        let mut md = Markdown::new(self, options, hooks, None);
        for root in self.roots() {
            walk(root, |node, enter| md.visit(node, enter));
        }
        md.finish()
    }

    /// Convert the document to Markdown (CommonMark + GFM tables and
    /// strikethrough) — handy for LLM prompts, RAG indexes and notes.
    ///
    /// Headings, paragraphs, emphasis, links, images, code spans, fenced code
    /// blocks (language from `class="language-…"`), nested lists, block quotes
    /// and tables map to their Markdown forms, and text is escaped so it renders
    /// as itself. Hidden elements (`<head>`, `<script>`, `hidden`, inline
    /// `display: none`, …) are skipped as in [`Dom::to_text`], and a
    /// `<select>` is the option it shows, as there. Blocks are separated by
    /// one blank line, `<br>` becomes a backslash hard break, and the output
    /// has no leading or trailing newline.
    ///
    /// A table cell with `colspan` or `rowspan` keeps its columns: the cell
    /// is written once, and the slots it covers are empty (Markdown tables
    /// cannot merge cells). Use [`NodeRef::table_rows`] for a grid that
    /// repeats the text instead.
    ///
    /// ```
    /// let dom = domq::parse(
    ///     "<h1>Title</h1><p>Some <b>bold</b> and a <a href='/x'>link</a>.</p>\
    ///      <ul><li>one</li><li>two</li></ul>",
    /// );
    /// assert_eq!(
    ///     dom.to_markdown(),
    ///     "# Title\n\nSome **bold** and a [link](/x).\n\n- one\n- two",
    /// );
    /// ```
    pub fn to_markdown(&self) -> String {
        self.markdown(&DEFAULT_OPTIONS, Plain)
    }
}

impl NodeRef<'_> {
    /// This node's subtree as Markdown with custom options; see [`MarkdownOptions`].
    ///
    /// ```
    /// use domq::{LinkStyle, MarkdownOptions};
    ///
    /// let dom = domq::parse("<div><p><a href='https://example.com'>Link</a></p></div>");
    /// let p = dom.find_by_tag("p").next().unwrap();
    /// let opts = MarkdownOptions::default().link_style(LinkStyle::Reference);
    /// assert_eq!(p.to_markdown_with(&opts), "[Link][1]\n\n[1]: https://example.com");
    /// ```
    pub fn to_markdown_with(&self, options: &MarkdownOptions) -> String {
        node_markdown(*self, options, Styled::new(self.dom(), options))
    }

    /// This node's subtree as Markdown; see [`Dom::to_markdown`].
    ///
    /// ```
    /// let dom = domq::parse(
    ///     "<div><pre><code class='language-rust'>fn main() {}\n</code></pre></div>",
    /// );
    /// let pre = dom.find_by_tag("pre").next().unwrap();
    /// assert_eq!(pre.to_markdown(), "```rust\nfn main() {}\n```");
    /// ```
    ///
    /// Hidden elements are left out only *inside* the node: called on a
    /// `<title>` (or `<template>`, `<noscript>`, …) itself, it converts that
    /// element's content.
    ///
    /// ```
    /// let dom = domq::parse("<head><title>Tom &amp; *Jerry*</title></head>");
    /// assert_eq!(dom.find_by_tag("title").next().unwrap().to_markdown(), r"Tom & \*Jerry\*");
    /// assert_eq!(dom.find_by_tag("head").next().unwrap().to_markdown(), "");
    /// ```
    pub fn to_markdown(&self) -> String {
        node_markdown(*self, &DEFAULT_OPTIONS, Plain)
    }
}

/// A node's subtree as Markdown, written with `hooks`.
fn node_markdown<'a, H: Hooks<'a>>(
    node: NodeRef<'a>,
    options: &'a MarkdownOptions,
    hooks: H,
) -> String {
    let mut md = Markdown::new(node.dom(), options, hooks, Some(node.id()));
    walk(node, |n, enter| md.visit(n, enter));
    md.finish()
}

/// What the options of [`Dom::to_markdown_with`] change, as hooks the
/// writer calls: [`Plain`] for `to_markdown`, whose hooks change nothing,
/// and [`Styled`] for `to_markdown_with`. The writer is generic over them,
/// so `to_markdown` compiles with `Plain`'s hooks folded away, and a build
/// that never calls `to_markdown_with` (the WebAssembly module) has none of
/// the options' code.
trait Hooks<'a>: Sized {
    /// How to write a link to `href` (trimmed), the element `a`; `heading`
    /// says whether it is in a heading.
    fn link(&self, a: NodeRef<'_>, href: &str, heading: bool) -> LinkUse;
    /// A link is closing: its content starts at byte `from` of `out`, and it
    /// points to `url`. Returns whether it adds nothing to its text, having
    /// taken its `[` out of `out` (the text stays); otherwise `url` may have
    /// changed.
    fn unlink(&self, out: &mut String, from: usize, url: &mut String) -> bool;
    /// Whether to write an image as its alt text; otherwise `src` may have
    /// changed.
    fn alt_only(&self, src: &mut String) -> bool;
    /// The markers to write.
    fn syntax(&self) -> Syntax;
    /// An element opens: `Some(descend)` when the hook wrote it (or left it
    /// out) itself.
    fn open(md: &mut Markdown<'a, Self>, node: NodeRef<'a>, tag: &str) -> Option<bool>;
    /// `word` of running text is next.
    fn word(md: &mut Markdown<'a, Self>, word: &str);
}

/// The markers the writer uses ([`MarkdownOptions::bullet`],
/// [`emphasis`](MarkdownOptions::emphasis), [`fence`](MarkdownOptions::fence),
/// [`heading_style`](MarkdownOptions::heading_style)).
#[derive(Clone, Copy)]
struct Syntax {
    /// A list item's bullet, and the one a list right after a list of the
    /// first uses.
    bullets: [&'static str; 2],
    strong: &'static str,
    emphasis: &'static str,
    fence: char,
    setext: bool,
}

/// The markers of `to_markdown`.
const SYNTAX: Syntax = Syntax {
    bullets: ["- ", "* "],
    strong: "**",
    emphasis: "*",
    fence: '`',
    setext: false,
};

/// How a link is written.
enum LinkUse {
    Keep,
    /// Its content, as plain text.
    Text,
    /// Nothing at all.
    Skip,
}

/// The hooks of `to_markdown`: every link and image as it is, the default
/// markers, no element written or left out otherwise.
struct Plain;

impl<'a> Hooks<'a> for Plain {
    fn link(&self, _: NodeRef<'_>, _: &str, _: bool) -> LinkUse {
        LinkUse::Keep
    }

    fn unlink(&self, _: &mut String, _: usize, _: &mut String) -> bool {
        false
    }

    fn alt_only(&self, _: &mut String) -> bool {
        false
    }

    fn syntax(&self) -> Syntax {
        SYNTAX
    }

    fn open(_: &mut Markdown<'a, Self>, _: NodeRef<'a>, _: &str) -> Option<bool> {
        None
    }

    fn word(_: &mut Markdown<'a, Self>, _: &str) {}
}

/// The hooks of [`Dom::to_markdown_with`]: its options.
struct Styled<'a> {
    options: &'a MarkdownOptions,
    /// What [`MarkdownOptions::minimal`] leaves out, when it is set.
    minimal: Option<Minimal>,
    syntax: Syntax,
    /// For [`MarkdownOptions::wrap`]: the column at byte `seen` of the
    /// current line, which is where it ended when last measured.
    col: usize,
    seen: usize,
}

impl<'a> Styled<'a> {
    fn new(dom: &Dom, options: &'a MarkdownOptions) -> Self {
        let (strong, emphasis) = match options.emphasis {
            '_' => ("__", "_"),
            _ => (SYNTAX.strong, SYNTAX.emphasis),
        };
        Styled {
            options,
            minimal: options.minimal.then(|| Minimal::new(dom, options)),
            syntax: Syntax {
                bullets: match options.bullet {
                    '*' => ["* ", "- "],
                    '+' => ["+ ", "- "],
                    _ => SYNTAX.bullets,
                },
                strong,
                emphasis,
                fence: if options.fence == '~' { '~' } else { '`' },
                setext: options.heading_style == HeadingStyle::Setext,
            },
            col: 0,
            seen: 0,
        }
    }

    /// The column the current line ends at, in characters, counting the
    /// containers' prefixes. Only what was added since the last call is
    /// read, so measuring stays linear.
    fn column(&mut self, line: &str, prefix: usize) -> usize {
        if line.len() < self.seen {
            // Cut back since: a new paragraph, or a link's `[` taken out.
            self.col = self.col.saturating_sub(self.seen - line.len());
            self.seen = line.len();
        }
        for c in line.get(self.seen..).unwrap_or("").chars() {
            self.col = if c == '\n' { 0 } else { self.col + 1 };
        }
        self.seen = line.len();
        self.col + prefix
    }
}

impl<'a> Hooks<'a> for Styled<'a> {
    fn link(&self, a: NodeRef<'_>, href: &str, heading: bool) -> LinkUse {
        match &self.minimal {
            Some(minimal) => minimal.link(a, href, heading),
            None => LinkUse::Keep,
        }
    }

    fn unlink(&self, out: &mut String, from: usize, url: &mut String) -> bool {
        self.minimal
            .as_ref()
            .is_some_and(|minimal| minimal.unlink(out, from, url))
    }

    fn alt_only(&self, src: &mut String) -> bool {
        self.minimal
            .as_ref()
            .is_some_and(|minimal| minimal.alt_only(src))
    }

    fn syntax(&self) -> Syntax {
        self.syntax
    }

    fn open(md: &mut Markdown<'a, Self>, node: NodeRef<'a>, tag: &str) -> Option<bool> {
        let options = md.hooks.options;
        let named = |tags: &[String]| tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
        if named(&options.skip_tags) {
            return Some(false);
        }
        // Inside code, elements are the code's text, as usual.
        if md.code.is_some() || !named(&options.keep_tags) {
            return None;
        }
        let html = node.to_html();
        let inline = tags::display(tag) == Display::Inline;
        if md.inline_only > 0 || inline {
            // Inline HTML, on the current line; a block where only inline
            // content goes is set off by spaces, as its text would be.
            md.space |= !inline;
            md.inline();
            for c in html.chars() {
                md.line.push(if matches!(c, '\n' | '\r') { ' ' } else { c });
            }
            md.space |= !inline;
        } else {
            // An HTML block of its own. A blank line would end it (except
            // the kinds that end at their end tag).
            let blank_ends = !matches!(tag, "pre" | "textarea" | "script" | "style");
            md.flush();
            md.sep(2);
            md.begin_block();
            let lines = html
                .lines()
                .filter(|l| !(blank_ends && l.trim().is_empty()));
            for (i, line) in lines.enumerate() {
                if i > 0 {
                    md.next_line(line.is_empty());
                }
                md.out
                    .push_str(if blank_ends { line.trim_end() } else { line });
            }
            md.sep(2);
        }
        Some(false)
    }

    fn word(md: &mut Markdown<'a, Self>, word: &str) {
        let Some(width) = md.hooks.options.wrap else {
            return;
        };
        // Only where a space goes, in a paragraph (not a heading or a table
        // cell), and not in a link's text once it has started (its footer
        // entry is one line, and Minimal reads it).
        let link = md
            .wraps
            .iter()
            .any(|w| matches!(w.mark, Mark::Link(_)) && w.used);
        if !md.space || md.breaks > 0 || md.inline_only > 0 || md.line.is_empty() || link {
            return;
        }
        let prefix = md
            .prefixes
            .iter()
            .map(|p| match p {
                Prefix::Quote(_) => 2,
                Prefix::Item { width, .. } => (*width).max(2),
            })
            .sum();
        // The closing markers held back go on this line.
        md.settle();
        let col = md.hooks.column(&md.line, prefix);
        if col + 1 + word.chars().count() > width {
            md.line.push('\n');
            md.space = false;
        }
    }
}

/// What [`MarkdownOptions::minimal`] leaves out (see [`Styled`]).
struct Minimal {
    /// Effective base URL for resolving relative links before checking [`pages`].
    base: Option<String>,
    /// The page's URL and its base URL, without their fragments: a link to
    /// either with a fragment is a link within the page (a relative `#id`
    /// becomes one when it is resolved).
    pages: [Option<String>; 2],
    /// Links are written as `text [1]`, with no `[` before the text.
    footer: bool,
}

impl Minimal {
    fn new(dom: &Dom, options: &MarkdownOptions) -> Minimal {
        let page = options.base_url.as_deref();
        let resolved_base = page.and_then(|b| dom.base_url(Some(b)));
        let own = |url: Option<&str>| {
            url.map(|u| crate::url::resolve_url(u, ""))
                .filter(|u| !u.is_empty())
        };
        Minimal {
            base: resolved_base,
            pages: [own(page), own(dom.base_url(page).as_deref())],
            footer: options.link_style == LinkStyle::Footer,
        }
    }
}

impl Minimal {
    fn link(&self, a: NodeRef<'_>, href: &str, heading: bool) -> LinkUse {
        let resolved = self
            .base
            .as_deref()
            .map(|b| crate::url::resolve_url(b, href));
        let target = resolved.as_deref().unwrap_or(href);
        let on_page = href.starts_with('#')
            || self.pages.iter().flatten().any(|page| {
                target
                    .strip_prefix(page.as_str())
                    .is_some_and(|rest| rest.starts_with('#'))
            });
        if !on_page {
            return if is_javascript_scheme(href) {
                LinkUse::Text
            } else {
                LinkUse::Keep
            };
        }
        // A heading's permalink: `#`, `¶`, an icon, nothing to read. Its
        // first few nodes tell, which keeps the work per link bounded; an
        // exhausted scan is treated as unknown so the text is kept.
        let alnum = |t: &str| t.chars().any(char::is_alphanumeric);
        let mut readable = false;
        for (seen, n) in a.descendants().enumerate() {
            if seen >= 16 {
                readable = true;
                break;
            }
            if n.text().is_some_and(alnum) || n.attr("alt").is_some_and(alnum) {
                readable = true;
                break;
            }
        }
        if heading && !readable {
            LinkUse::Skip
        } else {
            LinkUse::Text
        }
    }

    fn unlink(&self, out: &mut String, from: usize, url: &mut String) -> bool {
        let clean = strip_tracking(url);
        let text = out.get(from..).unwrap_or("");
        if reads_as_url(text, url) || clean.as_deref().is_some_and(|c| reads_as_url(text, c)) {
            // The text is the URL: it stays, without the `[` before it.
            if let Some(at) = from.checked_sub(1).filter(|_| !self.footer)
                && out.get(at..from) == Some("[")
            {
                out.remove(at);
                // Opening `[` suppressed line-start escaping for `>`, `-`, `+`, `=`.
                if at == 0 || out.as_bytes().get(at - 1) == Some(&b'\n') {
                    let word = out
                        .get(at..)
                        .unwrap_or("")
                        .split([' ', '\n'])
                        .next()
                        .unwrap_or("");
                    let first = word.as_bytes().first().copied().unwrap_or(0);
                    if first == b'>'
                        || (matches!(first, b'-' | b'+' | b'=') && word.bytes().all(|b| b == first))
                    {
                        out.insert(at, '\\');
                    }
                }
            }
            return true;
        }
        if let Some(clean) = clean {
            *url = clean;
        }
        false
    }

    fn alt_only(&self, src: &mut String) -> bool {
        let path = src.split(['?', '#']).next().unwrap_or("");
        let svg = strip_prefix_ci(src.trim_start(), "data:image/svg").is_some()
            || path
                .len()
                .checked_sub(4)
                .and_then(|at| path.get(at..))
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".svg"));
        if !svg && let Some(clean) = strip_tracking(src) {
            *src = clean;
        }
        svg
    }
}

/// `s` without `prefix`, matched ASCII case-insensitively.
fn strip_prefix_ci<'s>(s: &'s str, prefix: &str) -> Option<&'s str> {
    s.get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .and_then(|_| s.get(prefix.len()..))
}

/// Whether `url` has a `javascript:` scheme after dropping `\n`, `\r`, `\t`
/// (which browsers and [`push_destination`] ignore inside URLs).
fn is_javascript_scheme(url: &str) -> bool {
    let mut bytes = url
        .bytes()
        .filter(|&b| !matches!(b, b'\n' | b'\r' | b'\t'))
        .skip_while(u8::is_ascii_whitespace);
    b"javascript:"
        .iter()
        .all(|&want| bytes.next().is_some_and(|b| b.to_ascii_lowercase() == want))
}
/// Whether a link's text (Markdown) reads as its URL: the same but for
/// backslash escapes, a `scheme://` (or `mailto:`, `tel:`) and a trailing
/// `/`, ASCII case-insensitively.
fn reads_as_url(text: &str, url: &str) -> bool {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            continue;
        }
        plain.push(c);
    }
    let bare = |s: &str| -> String {
        let s = s.trim();
        let s = match s.split_once("://") {
            Some((scheme, rest)) if is_scheme(scheme) => rest,
            _ => strip_prefix_ci(s, "mailto:")
                .or_else(|| strip_prefix_ci(s, "tel:"))
                .unwrap_or(s),
        };
        String::from(s.strip_suffix('/').unwrap_or(s))
    };
    let (a, b) = (bare(&plain), bare(url));
    !a.is_empty() && a.eq_ignore_ascii_case(&b)
}

/// Whether `s` is a URL scheme: a letter, then letters, digits, `+`, `-`, `.`.
fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// An inline element whose content is wrapped in markers.
#[derive(Clone, Copy)]
enum Mark<'a> {
    Strong,
    Emphasis,
    Strike,
    Link(NodeRef<'a>),
}

/// An open [`Mark`]: `open` while its opening marker is in the current line,
/// `used` once it has wrapped any content.
#[derive(Clone, Copy)]
struct Wrap<'a> {
    mark: Mark<'a>,
    open: bool,
    used: bool,
    /// Whitespace was pending when the element opened.
    spaced: bool,
    /// Where its content starts in the current line, once `open`.
    from: usize,
}

impl Wrap<'_> {
    /// Whether the opening marker still has to be written before content. A
    /// link already written in an earlier block is not repeated.
    fn pending(&self) -> bool {
        match self.mark {
            Mark::Link(_) => !self.used,
            _ => !self.open,
        }
    }
}

/// A container that prefixes each line written inside it.
enum Prefix {
    /// `> `; `true` once a line has been written through it.
    Quote(bool),
    /// A list item: its list (index into `lists`), and the width of its marker
    /// — 0 until the marker is written on the item's first line.
    Item { list: Option<usize>, width: usize },
}

struct List {
    ordered: bool,
    /// `<ol reversed>`: numbers count down.
    reversed: bool,
    /// Uses the alternate marker (`*` or `)`), to stay apart from the list
    /// right before it.
    alt: bool,
    next: u32,
    /// Whether an item has been written (later items then follow tightly).
    written: bool,
}

/// Text captured verbatim for a code span or a fenced code block.
struct Code<'a> {
    buf: String,
    block: bool,
    /// Nothing captured yet: a leading newline is dropped (as after `<pre>`).
    fresh: bool,
    lang: &'a str,
}

/// A GFM table being collected; it is written when the `<table>` closes.
#[derive(Default)]
struct Table {
    rows: Vec<TableRow>,
    cells: Vec<Cell>,
    /// Which `<thead>`/`<tbody>`/`<tfoot>` the rows being collected are in.
    group: usize,
}

/// One row of a table being collected.
struct TableRow {
    group: usize,
    cells: Vec<Cell>,
}

/// One cell: its Markdown, and how many columns and rows it spans.
struct Cell {
    text: String,
    colspan: usize,
    rowspan: usize,
}

/// What an open element changed, undone when it closes.
#[derive(Clone, Copy, Default)]
struct Frame {
    block: bool,
    space: bool,
    mark: bool,
    prefix: bool,
    list: bool,
    inline: bool,
    heading: bool,
    code: bool,
    role: Role,
}

#[derive(Clone, Copy, Default)]
enum Role {
    #[default]
    None,
    Table,
    Row,
    Cell,
}

#[derive(Clone)]
struct RefDef {
    id: usize,
    url: String,
    title: Option<String>,
    text: String,
}

/// The link definitions of `LinkStyle::Reference` and `Footer`, in order of
/// first use, with an index so that finding a repeated link is a lookup, not a
/// scan of every earlier one.
#[derive(Default)]
struct References {
    defs: Vec<RefDef>,
    /// Position in `defs` of each distinct `(url, title)`, keyed by
    /// [`reference_key`].
    index: BTreeMap<String, usize>,
}

struct Markdown<'a, H> {
    out: String,
    /// Separation owed before the next block: 1 = new line, 2 = blank line.
    sep: u8,
    prefixes: Vec<Prefix>,
    lists: Vec<List>,
    /// The last list to close: (container depth, output length then, ordered,
    /// alternate marker). A list of the same kind opening right there must
    /// switch markers, or Markdown would merge the two.
    last_list: Option<(usize, usize, bool, bool)>,
    frames: Vec<Frame>,
    /// The current paragraph's inline Markdown (hard breaks are `\` + `\n`).
    line: String,
    space: bool,
    breaks: u8,
    wraps: Vec<Wrap<'a>>,
    /// Closing markers of spans that just ended, held back so an adjacent span
    /// of the same kind can continue instead.
    /// The marks to close before the next content, and where each one's
    /// content starts in the line.
    closing: Vec<(Mark<'a>, usize)>,
    /// An inline code span held back so adjacent `<code>`s join into one.
    code_run: String,
    heading: u8,
    /// Depth of contexts that only take inline content (headings, table cells).
    inline_only: u32,
    code: Option<Code<'a>>,
    table: Option<Table>,
    /// The `colspan` and `rowspan` of the cell being written.
    cell_span: (usize, usize),
    /// The node `NodeRef::to_markdown` was called on: shown even if hidden.
    root: Option<NodeId>,
    /// `<noscript>` holds the document's content (see
    /// [`super::noscript_is_content`]): show it as a block.
    noscript: bool,
    options: &'a MarkdownOptions,
    base: Option<String>,
    references: References,
    /// What the options change.
    hooks: H,
}

impl<'a, H: Hooks<'a>> Markdown<'a, H> {
    fn new(dom: &Dom, options: &'a MarkdownOptions, hooks: H, root: Option<NodeId>) -> Self {
        let base = options
            .base_url
            .as_deref()
            .and_then(|b| dom.base_url(Some(b)));
        Markdown {
            out: String::new(),
            sep: 0,
            prefixes: Vec::new(),
            lists: Vec::new(),
            last_list: None,
            frames: Vec::new(),
            line: String::new(),
            space: false,
            breaks: 0,
            wraps: Vec::new(),
            closing: Vec::new(),
            code_run: String::new(),
            heading: 0,
            inline_only: 0,
            code: None,
            table: None,
            cell_span: (1, 1),
            root,
            noscript: dom.noscript_is_content(),
            options,
            base,
            references: References::default(),
            hooks,
        }
    }

    fn visit(&mut self, node: NodeRef<'a>, enter: bool) -> bool {
        match node.kind() {
            NodeKind::Text(t) => self.text(t),
            NodeKind::Element { tag } if enter => return self.open(node, tag),
            NodeKind::Element { .. } => self.close(),
            NodeKind::Comment(_) | NodeKind::Doctype(_) => {}
        }
        false
    }

    fn open(&mut self, node: NodeRef<'a>, tag: &'a str) -> bool {
        if self.root != Some(node.id()) && node.hides_itself() {
            return false;
        }
        if let Some(descend) = H::open(self, node, tag) {
            return descend;
        }
        let mut display = match tag {
            "noscript" if self.noscript => Display::Block,
            _ => tags::display(tag),
        };
        if display == Display::Hidden {
            if self.root != Some(node.id()) {
                return false;
            }
            // The node itself, though hidden: a block.
            display = Display::Block;
        }
        if tag == "select" {
            // The option it shows, set off from a label that runs into it.
            self.space = true;
            shown_option(node, &mut |n, enter| self.visit(n, enter));
            return false;
        }
        let mut f = Frame::default();
        if let Some(code) = &mut self.code {
            // Inside code only the line structure matters.
            if tag == "br" {
                code.br();
            } else if display != Display::Inline {
                code.newline();
                f.block = true;
            }
            self.frames.push(f);
            return true;
        }
        let top = self.inline_only == 0;
        match tag {
            "br" if !top => self.space = true,
            "br" if !self.line.is_empty() || !self.code_run.is_empty() => {
                self.breaks = (self.breaks + 1).min(2);
            }
            "hr" if top => {
                self.block(&mut f);
                self.begin_block();
                // After a `-` bullet, `- ---` would be one thematic break and
                // the list would be gone: a different character keeps the item.
                let line = self.out.rsplit('\n').next().unwrap_or("");
                let after_dashes =
                    line.contains('-') && line.bytes().all(|b| matches!(b, b'-' | b' '));
                self.out.push_str(if after_dashes { "***" } else { "---" });
            }
            "img" => self.image(node),
            "code" | "kbd" | "samp" | "tt" => self.start_code(&mut f, false, ""),
            "pre" if top => {
                self.block(&mut f);
                self.start_code(&mut f, true, code_lang(node));
            }
            "pre" => {
                self.block(&mut f); // only inline content allowed: a space
                self.start_code(&mut f, false, "");
            }
            "strong" | "b" => f.mark = self.push_mark(Mark::Strong),
            "em" | "i" => f.mark = self.push_mark(Mark::Emphasis),
            "del" | "s" | "strike" => f.mark = self.push_mark(Mark::Strike),
            "a" if node.attr("href").is_some_and(|h| !h.trim().is_empty()) => {
                let href = node.attr("href").unwrap_or("").trim();
                match self.hooks.link(node, href, self.heading > 0) {
                    LinkUse::Skip => return false,
                    LinkUse::Keep if !(self.options.drop_data_uris && is_data_uri(href)) => {
                        f.mark = self.push_mark(Mark::Link(node));
                    }
                    _ => {}
                }
            }
            "dt" => {
                self.block(&mut f);
                f.mark = self.push_mark(Mark::Strong);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if top => {
                self.block(&mut f);
                self.heading = tag.as_bytes().get(1).map_or(1, |b| b.saturating_sub(b'0'));
                self.inline_only += 1;
                f.heading = true;
                f.inline = true;
            }
            "ul" | "ol" | "menu" if top => {
                self.flush();
                let ordered = tag == "ol";
                let reversed = ordered && node.has_attr("reversed");
                let start = number(node.attr("start")).unwrap_or_else(|| {
                    if reversed {
                        let items = node.child_elements().filter(|c| c.tag_name() == Some("li"));
                        items.count() as i64
                    } else {
                        1
                    }
                });
                // A list nested in an item follows the item's text tightly,
                // except an ordered one that does not start at 1: it cannot
                // interrupt a paragraph, so it needs a blank line.
                let nested = matches!(self.prefixes.last(), Some(Prefix::Item { .. }));
                let first = node
                    .child_elements()
                    .find(|c| c.tag_name() == Some("li"))
                    .and_then(|li| number(li.attr("value")))
                    .unwrap_or(start)
                    .clamp(0, MAX_NUMBER);
                let tight = nested && !(ordered && first != 1 && self.prefixes.len() < MAX_NEST);
                self.sep(if tight { 1 } else { 2 });
                f.block = true;
                if self.prefixes.len() < MAX_NEST {
                    // Right after a list of the same kind (nothing between)?
                    let depth = self.prefixes.len();
                    let alt = matches!(self.last_list, Some((d, at, o, false))
                        if d == depth && at == self.out.len() && o == ordered);
                    self.lists.push(List {
                        ordered,
                        reversed,
                        alt,
                        next: start.clamp(0, MAX_NUMBER) as u32,
                        written: false,
                    });
                    f.list = true;
                }
            }
            "li" if top => {
                self.flush();
                let list = self.frames.last().filter(|p| p.list);
                let list = list.and_then(|_| self.lists.len().checked_sub(1));
                // `<li value>` renumbers from this item on.
                if let (Some(l), Some(v)) = (
                    list.and_then(|i| self.lists.get_mut(i)),
                    number(node.attr("value")),
                ) {
                    l.next = v.clamp(0, MAX_NUMBER) as u32;
                }
                // Items of one list are tight: a single newline between them.
                if list
                    .and_then(|i| self.lists.get(i))
                    .is_some_and(|l| l.written)
                {
                    self.force_sep(1);
                } else {
                    self.sep(1);
                }
                f.block = true;
                if self.prefixes.len() < MAX_NEST {
                    self.prefixes.push(Prefix::Item { list, width: 0 });
                    self.last_list = None; // a list in a new item is apart anyway
                    f.prefix = true;
                } else {
                    self.sep(2);
                }
            }
            "blockquote" if top => {
                self.block(&mut f);
                if self.prefixes.len() < MAX_NEST {
                    self.prefixes.push(Prefix::Quote(false));
                    f.prefix = true;
                }
            }
            "table" if top && self.table.is_none() => {
                self.block(&mut f);
                self.table = Some(Table::default());
                f.role = Role::Table;
            }
            "tr" | "td" | "th" if top && self.table.is_some() => {
                self.flush(); // stray text inside a table goes before it
                if tag == "tr" {
                    if let Some(t) = &mut self.table {
                        t.end_row();
                    }
                    f.role = Role::Row;
                } else {
                    self.inline_only += 1;
                    f.role = Role::Cell;
                    f.inline = true;
                    self.cell_span = (span(node.attr("colspan")), span(node.attr("rowspan")));
                }
            }
            // Spans stop at the end of their row group.
            "thead" | "tbody" | "tfoot" if top && self.table.is_some() => {
                if let Some(t) = &mut self.table {
                    t.end_row();
                    t.group += 1;
                }
                self.block(&mut f);
            }
            "td" | "th" => {
                self.space = true;
                f.space = true;
            }
            _ if display != Display::Inline => self.block(&mut f),
            _ => {}
        }
        self.frames.push(f);
        true
    }

    fn close(&mut self) {
        let Some(f) = self.frames.pop() else {
            return;
        };
        if f.code {
            self.end_code();
        } else if let Some(code) = &mut self.code {
            if f.block {
                code.newline();
            }
            return;
        }
        if f.mark {
            self.pop_mark();
        }
        match f.role {
            Role::Cell => {
                let text = self.take_cell();
                let (colspan, rowspan) = self.cell_span;
                if let Some(t) = &mut self.table {
                    t.cells.push(Cell {
                        text,
                        colspan,
                        rowspan,
                    });
                }
            }
            Role::Row => {
                if let Some(t) = &mut self.table {
                    t.end_row();
                }
            }
            Role::Table => {
                self.flush();
                if let Some(t) = self.table.take() {
                    self.emit_table(t);
                }
            }
            Role::None => {}
        }
        if f.block {
            self.flush();
        }
        if f.heading {
            self.heading = 0;
        }
        if f.inline {
            self.inline_only = self.inline_only.saturating_sub(1);
        }
        if f.prefix {
            self.prefixes.pop();
        }
        if f.list
            && let Some(l) = self.lists.pop()
        {
            self.last_list = Some((self.prefixes.len(), self.out.len(), l.ordered, l.alt));
        }
        if f.block {
            self.sep(2);
        }
        if f.space {
            self.space = true;
        }
    }

    /// A block-level element: its content becomes its own paragraph, or is just
    /// set off by a space where only inline content is allowed.
    fn block(&mut self, f: &mut Frame) {
        if self.inline_only > 0 {
            self.space = true;
            f.space = true;
        } else {
            self.flush();
            self.sep(2);
            f.block = true;
        }
    }

    // --- inline content ---------------------------------------------------

    fn text(&mut self, text: &str) {
        if let Some(code) = &mut self.code {
            code.push(text);
            return;
        }
        let text = without_soft_hyphens(text);
        for (i, word) in text.split(is_space).enumerate() {
            if i > 0 {
                self.space = true;
            }
            if !word.is_empty() {
                H::word(self, word);
                self.inline();
                escape_trailing_opener(&mut self.line, word);
                let line_start =
                    self.inline_only == 0 && (self.line.is_empty() || self.line.ends_with('\n'));
                escape(&mut self.line, word, line_start);
            }
        }
    }

    /// Settle what is held back — a code span and closing markers — then
    /// pending whitespace, hard breaks and opening markers, before inline
    /// content.
    fn inline(&mut self) {
        self.settle();
        if !self.line.is_empty() {
            if self.breaks > 0 {
                for _ in 0..self.breaks {
                    self.line.push_str("\\\n");
                }
            } else if self.space {
                self.line.push(' ');
            }
        }
        self.breaks = 0;
        self.space = false;
        let footer = self.options.link_style == LinkStyle::Footer;
        let syntax = self.hooks.syntax();
        for w in self.wraps.iter_mut().filter(|w| w.pending()) {
            w.open = true;
            w.used = true;
            self.line.push_str(match w.mark {
                Mark::Strong => syntax.strong,
                Mark::Emphasis => syntax.emphasis,
                Mark::Strike => "~~",
                // A footer link is `text [1]`: no brackets round the text.
                Mark::Link(_) if footer => "",
                Mark::Link(_) => "[",
            });
            w.from = self.line.len();
        }
    }

    /// Write the held-back code span and closing markers.
    fn settle(&mut self) {
        if !self.code_run.is_empty() {
            push_code_span(&mut self.line, &self.code_run);
            self.code_run.clear();
        }
        let marks = core::mem::take(&mut self.closing);
        for (mark, from) in marks {
            push_close(
                &mut self.line,
                mark,
                from,
                self.options,
                self.base.as_deref(),
                &mut self.references,
                &self.hooks,
            );
        }
    }

    fn push_mark(&mut self, mark: Mark<'a>) -> bool {
        // A nested duplicate (`<b><b>`, a link in a link) would only add noise.
        let kind = mem::discriminant(&mark);
        if self
            .wraps
            .iter()
            .any(|w| mem::discriminant(&w.mark) == kind)
        {
            return false;
        }
        // The same span just ended (`<b>a</b><b>b</b>`): carry on with it.
        let resume = !matches!(mark, Mark::Link(_))
            && !self.space
            && self.breaks == 0
            && self
                .closing
                .last()
                .is_some_and(|(m, _)| mem::discriminant(m) == kind)
            && !self.wraps.iter().any(Wrap::pending);
        if resume {
            self.closing.pop();
        }
        self.wraps.push(Wrap {
            mark,
            open: resume,
            used: resume,
            spaced: self.space,
            from: 0,
        });
        true
    }

    fn pop_mark(&mut self) {
        if let Some(Wrap {
            mark: Mark::Link(a),
            used: false,
            spaced,
            ..
        }) = self.wraps.last().copied()
            && !self.options.minimal
        {
            // A link with no visible text: use its URL as the text. Whitespace
            // that was inside it goes after it.
            let after = !spaced && mem::take(&mut self.space);
            let raw_href = a.attr("href").unwrap_or("").trim();
            let url = match &self.base {
                Some(base) => crate::url::resolve_url(base, raw_href),
                None => raw_href.to_string(),
            };
            self.text(&url);
            self.space |= after;
        }
        if let Some(w) = self.wraps.pop()
            && w.open
        {
            self.closing.push((w.mark, w.from));
        }
    }

    fn image(&mut self, img: NodeRef<'_>) {
        match self.options.image_style {
            ImageStyle::Drop => return,
            ImageStyle::AltOnly => {
                let alt = img.attr("alt").unwrap_or("");
                self.text(alt);
                return;
            }
            ImageStyle::Keep => {}
        }
        let alt = img.attr("alt").unwrap_or("");
        let raw_src = img.attr("src").unwrap_or("").trim();
        if raw_src.is_empty() {
            self.text(alt);
            return;
        }
        if self.options.drop_data_uris && is_data_uri(raw_src) {
            self.text(alt);
            return;
        }
        let mut src = match &self.base {
            Some(base) => crate::url::resolve_url(base, raw_src),
            None => raw_src.to_string(),
        };
        if self.hooks.alt_only(&mut src) {
            self.text(alt);
            return;
        }
        self.inline();
        self.line.push_str("![");
        let alt = without_soft_hyphens(alt);
        for (i, word) in alt.split(is_space).filter(|w| !w.is_empty()).enumerate() {
            if i > 0 {
                self.line.push(' ');
            }
            escape(&mut self.line, word, false);
        }
        self.line.push_str("](");
        push_destination(&mut self.line, &src);
        push_title(&mut self.line, img.attr("title"));
        self.line.push(')');
    }

    fn start_code(&mut self, f: &mut Frame, block: bool, lang: &'a str) {
        self.code = Some(Code {
            buf: String::new(),
            block,
            fresh: block,
            lang,
        });
        f.code = true;
    }

    fn end_code(&mut self) {
        let Some(code) = self.code.take() else {
            return;
        };
        if code.block {
            self.code_block(&code.buf, code.lang);
            return;
        }
        let mut text = String::new();
        for word in code.buf.split(is_space).filter(|w| !w.is_empty()) {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(word);
        }
        if text.is_empty() {
            return;
        }
        // Right after another span (`<code>a</code><code>b</code>`): join them,
        // since two spans side by side would parse as one with a literal fence.
        let adjacent = !self.code_run.is_empty()
            && self.closing.is_empty()
            && !self.space
            && self.breaks == 0
            && !self.wraps.iter().any(Wrap::pending);
        if adjacent {
            self.code_run.push_str(&text);
        } else {
            self.inline();
            self.code_run = text;
        }
    }

    // --- blocks -----------------------------------------------------------

    /// End the current paragraph: close its open markers and write it out.
    fn flush(&mut self) {
        self.finish_line();
        if self.line.is_empty() {
            return;
        }
        let line = mem::take(&mut self.line);
        self.begin_block();
        // A setext heading (levels 1 and 2), unless a `|` could make its
        // underline a table's delimiter row.
        let setext = self.hooks.syntax().setext
            && matches!(self.heading, 1 | 2)
            && !line.contains(['|', '\n']);
        if self.heading > 0 && !setext {
            push_n(&mut self.out, '#', usize::from(self.heading));
            self.out.push(' ');
        }
        let start = self.out.len();
        for (i, part) in line.split('\n').enumerate() {
            if i > 0 {
                self.next_line(false);
            }
            if self.heading > 0 && i == 0 && !setext {
                self.out.push_str(part);
            } else {
                if setext {
                    // Its text starts the line, where it must not read as a
                    // quote, a bullet or a thematic break.
                    let word = part.split(' ').next().unwrap_or("");
                    let marker = |c: u8| word.bytes().all(|b| b == c);
                    if part.starts_with('>') || b"-+=".iter().any(|&c| marker(c)) {
                        self.out.push('\\');
                    }
                }
                push_line_start_escaped(&mut self.out, part, i > 0);
            }
        }
        if setext {
            // As wide as the text written (an underline of any width works).
            let width = self
                .out
                .get(start..)
                .map_or(0, |t| t.chars().count())
                .max(3);
            self.next_line(false);
            push_n(
                &mut self.out,
                if self.heading == 1 { '=' } else { '-' },
                width,
            );
        }
        self.line = line;
        self.line.clear();
    }

    /// Close the markers open in the current line (they reopen lazily if the
    /// element continues into the next block) and drop pending whitespace.
    fn finish_line(&mut self) {
        self.settle();
        for i in (0..self.wraps.len()).rev() {
            if self.wraps[i].open {
                self.wraps[i].open = false;
                let (mark, from) = (self.wraps[i].mark, self.wraps[i].from);
                push_close(
                    &mut self.line,
                    mark,
                    from,
                    self.options,
                    self.base.as_deref(),
                    &mut self.references,
                    &self.hooks,
                );
            }
        }
        self.space = false;
        self.breaks = 0;
    }

    /// Start a block's first line: the owed separation, then the prefixes.
    fn begin_block(&mut self) {
        if !self.out.is_empty() {
            if self.sep >= 2 {
                self.next_line(true);
            }
            self.out.push('\n');
        }
        self.sep = 0;
        self.write_prefix(false);
    }

    fn next_line(&mut self, blank: bool) {
        self.out.push('\n');
        self.write_prefix(blank);
    }

    /// Write the container prefixes for a new line. A blank line stops at the
    /// first container that has not written a line yet (the blank line comes
    /// before it), and carries no trailing spaces.
    fn write_prefix(&mut self, blank: bool) {
        let bullets = self.hooks.syntax().bullets;
        let Markdown {
            out,
            prefixes,
            lists,
            ..
        } = self;
        for prefix in prefixes.iter_mut() {
            match prefix {
                Prefix::Quote(started) => {
                    if !*started {
                        if blank {
                            break;
                        }
                        *started = true;
                    }
                    out.push_str("> ");
                }
                Prefix::Item { width, .. } if *width > 0 => push_n(out, ' ', *width),
                Prefix::Item { .. } if blank => break,
                Prefix::Item { list, width } => {
                    let at = out.len();
                    match list.and_then(|i| lists.get_mut(i)) {
                        Some(l) if l.ordered => {
                            push_usize(out, l.next as usize);
                            out.push(if l.alt { ')' } else { '.' });
                            out.push(' ');
                            l.next = if l.reversed {
                                l.next.saturating_sub(1)
                            } else {
                                l.next.saturating_add(1).min(MAX_NUMBER as u32)
                            };
                            l.written = true;
                        }
                        Some(l) => {
                            out.push_str(bullets[usize::from(l.alt)]);
                            l.written = true;
                        }
                        None => out.push_str(bullets[0]),
                    }
                    *width = out.len() - at;
                }
            }
        }
        if blank {
            let end = out.trim_end_matches(' ').len();
            out.truncate(end);
        }
    }

    /// Whether the innermost container has written a line. Until it has, the
    /// separation requested when it opened stands; requests from inside it are
    /// ignored (they would land before its marker).
    fn started(&self) -> bool {
        match self.prefixes.last() {
            Some(Prefix::Quote(started)) => *started,
            Some(Prefix::Item { width, .. }) => *width > 0,
            None => true,
        }
    }

    fn sep(&mut self, n: u8) {
        if self.started() {
            self.sep = self.sep.max(n);
        }
    }

    fn force_sep(&mut self, n: u8) {
        if self.started() {
            self.sep = n;
        }
    }

    fn code_block(&mut self, raw: &str, lang: &str) {
        let body = raw.trim_end();
        if body.trim_start().is_empty() {
            return;
        }
        let mark = self.hooks.syntax().fence;
        let fence = longest_run(body, mark).max(2) + 1;
        self.begin_block();
        push_n(&mut self.out, mark, fence);
        self.out.push_str(lang);
        for line in body.split('\n') {
            self.next_line(line.is_empty());
            self.out.push_str(line);
        }
        self.next_line(false);
        push_n(&mut self.out, mark, fence);
    }

    fn take_cell(&mut self) -> String {
        self.finish_line();
        let cell = self.line.trim().replace('|', "\\|");
        self.line.clear();
        cell
    }

    fn emit_table(&mut self, mut table: Table) {
        table.end_row();
        let rows = table.grid();
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let Some((head, body)) = rows.split_first().filter(|_| cols > 0) else {
            return;
        };
        // GFM needs a header row: the first row is it, whatever its cells are,
        // so rows are never reordered.
        let pad = if cols <= MAX_PAD { cols } else { 0 };
        self.sep(2);
        self.begin_block();
        push_row(&mut self.out, head, cols);
        self.next_line(false);
        self.out.push('|');
        for _ in 0..cols {
            self.out.push_str(" --- |");
        }
        for cells in body {
            self.next_line(false);
            push_row(&mut self.out, cells, pad);
        }
    }

    fn finish(mut self) -> String {
        self.flush();
        let end = self.out.trim_end().len();
        self.out.truncate(end);
        if !self.references.defs.is_empty() {
            match self.options.link_style {
                LinkStyle::Inline => {}
                LinkStyle::Reference => {
                    if !self.out.is_empty() {
                        self.out.push_str("\n\n");
                    }
                    for (i, r) in self.references.defs.iter().enumerate() {
                        if i > 0 {
                            self.out.push('\n');
                        }
                        self.out.push('[');
                        push_usize(&mut self.out, r.id);
                        self.out.push_str("]: ");
                        push_destination(&mut self.out, &r.url);
                        push_title(&mut self.out, r.title.as_deref());
                    }
                }
                LinkStyle::Footer => {
                    if !self.out.is_empty() {
                        self.out.push_str("\n\n");
                    }
                    self.out.push_str("### Links\n\n");
                    for (i, r) in self.references.defs.iter().enumerate() {
                        if i > 0 {
                            self.out.push('\n');
                        }
                        push_usize(&mut self.out, r.id);
                        self.out.push_str(". [");
                        if r.text.is_empty() {
                            // Nothing to read (an empty link): the URL.
                            for c in r.url.chars() {
                                if matches!(c, '[' | ']' | '\\') {
                                    self.out.push('\\');
                                }
                                self.out.push(c);
                            }
                        } else {
                            // Already escaped Markdown.
                            self.out.push_str(&r.text);
                        }
                        self.out.push_str("](");
                        push_destination(&mut self.out, &r.url);
                        push_title(&mut self.out, r.title.as_deref());
                        self.out.push(')');
                    }
                }
            }
        }
        let end = self.out.trim_end().len();
        self.out.truncate(end);
        self.out
    }
}

impl Code<'_> {
    fn push(&mut self, text: &str) {
        let text = if mem::take(&mut self.fresh) {
            skip_newline(text)
        } else {
            text
        };
        push_verbatim(&mut self.buf, text);
    }

    fn br(&mut self) {
        self.fresh = false;
        self.buf.push(if self.block { '\n' } else { ' ' });
    }

    /// A block boundary inside code: make sure the next text starts a line.
    fn newline(&mut self) {
        if !self.block {
            self.buf.push(' ');
        } else if !self.buf.is_empty() && !self.buf.ends_with('\n') {
            self.buf.push('\n');
        }
    }
}

impl Table {
    fn end_row(&mut self) {
        if !self.cells.is_empty() {
            self.rows.push(TableRow {
                group: self.group,
                cells: mem::take(&mut self.cells),
            });
        }
    }

    /// The rows as a grid of cell Markdown, a spanning cell followed by empty
    /// cells for the columns it covers (and, below it, for the rows): Markdown
    /// tables cannot merge cells, and this keeps every cell under its column.
    /// Spans work as in [`NodeRef::table_rows`]: they stop at the end of their
    /// row group, `rowspan=0` covers the rest of it, and a table's spans add
    /// at most a bounded number of cells.
    fn grid(self) -> Vec<Vec<String>> {
        let rows = self.rows;
        let own: usize = rows.iter().map(|r| r.cells.len()).sum();
        let mut budget = SPAN_CELLS.saturating_add(own.saturating_mul(SPAN_FACTOR));
        // Where each row's group ends (for `rowspan=0` and the cut-off).
        let mut group_end = alloc::vec![rows.len(); rows.len()];
        for i in (0..rows.len().saturating_sub(1)).rev() {
            let same = rows.get(i).map(|r| r.group) == rows.get(i + 1).map(|r| r.group);
            let next = group_end.get(i + 1).copied().unwrap_or(rows.len());
            if let Some(end) = group_end.get_mut(i) {
                *end = if same { next } else { i + 1 };
            }
        }
        let mut out = Vec::with_capacity(rows.len());
        // Per column: how many more rows a `rowspan` above still covers.
        let mut covered: Vec<usize> = Vec::new();
        let mut group = None;
        for (i, row) in rows.into_iter().enumerate() {
            if group != Some(row.group) {
                covered.clear();
                group = Some(row.group);
            }
            let rows_left = group_end.get(i).copied().unwrap_or(i + 1).saturating_sub(i);
            let mut line: Vec<String> = Vec::with_capacity(row.cells.len());
            // Columns that a `rowspan` above covers are empty here.
            let skip = |line: &mut Vec<String>, covered: &mut Vec<usize>| {
                while let Some(left) = covered.get_mut(line.len()).filter(|n| **n > 0) {
                    *left -= 1;
                    line.push(String::new());
                }
            };
            for mut cell in row.cells {
                skip(&mut line, &mut covered);
                let colspan = cell.colspan.clamp(1, MAX_SPAN);
                let rowspan = match cell.rowspan {
                    0 => rows_left,
                    n => n.min(rows_left),
                }
                .clamp(1, MAX_SPAN);
                let extra = colspan.saturating_mul(rowspan).saturating_sub(1);
                let (colspan, rowspan) = if extra <= budget {
                    budget -= extra;
                    (colspan, rowspan)
                } else {
                    (1, 1)
                };
                let col = line.len();
                if covered.len() < col + colspan {
                    covered.resize(col + colspan, 0);
                }
                for c in 0..colspan {
                    if let Some(n) = covered.get_mut(col + c) {
                        // A cell overlapping an earlier `rowspan` takes the column.
                        *n = rowspan - 1;
                    }
                    line.push(if c == 0 {
                        mem::take(&mut cell.text)
                    } else {
                        String::new()
                    });
                }
            }
            skip(&mut line, &mut covered);
            // A `rowspan` reaching past the row's last cell: empty cells
            // up to it.
            loop {
                skip(&mut line, &mut covered);
                let more = covered
                    .get(line.len()..)
                    .is_some_and(|rest| rest.iter().any(|&n| n > 0));
                if !more {
                    break;
                }
                if budget == 0 {
                    covered.clear();
                    break;
                }
                budget -= 1;
                line.push(String::new());
            }
            let used = covered.iter().rposition(|&n| n > 0).map_or(0, |i| i + 1);
            covered.truncate(used);
            out.push(line);
        }
        out
    }
}

/// An integer attribute value (`start`, `value`).
fn number(value: Option<&str>) -> Option<i64> {
    value.and_then(|v| v.trim().parse().ok())
}

/// An inline code span; its fence is longer than any backtick run inside.
fn push_code_span(out: &mut String, text: &str) {
    let fence = longest_run(text, '`') + 1;
    let pad = text.starts_with('`') || text.ends_with('`');
    push_n(out, '`', fence);
    if pad {
        out.push(' ');
    }
    out.push_str(text);
    if pad {
        out.push(' ');
    }
    push_n(out, '`', fence);
}

/// The language of a code block, from `class="language-x"` (or `lang-x`) on
/// the `<pre>` or on its `<code>` child.
fn code_lang<'a>(pre: NodeRef<'a>) -> &'a str {
    let lang = |n: NodeRef<'a>| {
        n.classes().find_map(|c| {
            c.strip_prefix("language-")
                .or_else(|| c.strip_prefix("lang-"))
        })
    };
    lang(pre)
        .or_else(|| {
            pre.child_elements()
                .find(|c| c.tag_name() == Some("code"))
                .and_then(lang)
        })
        .filter(|l| !l.contains('`'))
        .unwrap_or("")
}

/// Append a finished line of a paragraph, escaping the block syntax its text
/// formed across nodes, where [`escape`] only saw one word at a time:
/// `<span>1</span>. x` and `1<!-- -->. x` (React's server rendering) read as
/// an ordered list, and, after a hard break (`later`), a line of only `|`,
/// `-` and `:` is a table's delimiter row.
fn push_line_start_escaped(out: &mut String, line: &str, later: bool) {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let marker = (1..=9).contains(&digits)
        && matches!(line.as_bytes().get(digits), Some(b'.' | b')'))
        && matches!(line.as_bytes().get(digits + 1), None | Some(b' '));
    if marker {
        out.push_str(line.get(..digits).unwrap_or_default());
        out.push('\\');
        out.push_str(line.get(digits..).unwrap_or_default());
    } else if later
        && line.contains('|')
        && line.contains('-')
        && line.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' '))
    {
        for c in line.chars() {
            if c == '|' {
                out.push('\\');
            }
            out.push(c);
        }
    } else {
        out.push_str(line);
    }
}

/// Escape a trailing `&` or `<` left unescaped on `line` when `next_word`
/// begins with a character that would turn it into a character reference or
/// HTML tag across text-node boundaries.
fn escape_trailing_opener(line: &mut String, next_word: &str) {
    let Some(next) = next_word.chars().next() else {
        return;
    };
    let needs_escape = match line.as_bytes().last() {
        Some(b'&') => next.is_ascii_alphanumeric() || next == '#',
        Some(b'<') => next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?'),
        _ => false,
    };
    if !needs_escape {
        return;
    }
    let backslashes = line
        .bytes()
        .rev()
        .skip(1)
        .take_while(|&b| b == b'\\')
        .count();
    if backslashes % 2 == 0
        && let Some(ch) = line.pop()
    {
        line.push('\\');
        line.push(ch);
    }
}

/// Append one word (no whitespace) of text, escaping what Markdown would
/// otherwise interpret. `line_start` adds the checks for block syntax (`#`,
/// `>`, list markers, …) that only matters at the start of a line.
fn escape(out: &mut String, word: &str, line_start: bool) {
    let bytes = word.as_bytes();
    let first = bytes.first().copied().unwrap_or(0);
    let all = |b: u8| bytes.iter().all(|&x| x == b);
    // Byte offset of a character that needs escaping because of where it is.
    let at = if all(b'#') {
        Some(0) // an ATX heading marker or closing sequence
    } else if !line_start {
        None
    } else if first == b'>' || (matches!(first, b'-' | b'+' | b'=') && all(first)) {
        Some(0) // block quote, bullet, thematic break or setext underline
    } else {
        // An ordered-list marker: up to nine digits, then `.` or `)`.
        let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        let marker = (1..=9).contains(&digits)
            && bytes.len() == digits + 1
            && matches!(bytes.get(digits), Some(b'.' | b')'));
        marker.then_some(digits)
    };
    let mut prev = None;
    let mut chars = word.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = chars.peek().map(|&(_, n)| n);
        let escaped = match c {
            '\\' | '*' | '`' | '[' | ']' | '~' => true,
            // `_` inside a word cannot open or close emphasis.
            '_' => {
                !(prev.is_some_and(char::is_alphanumeric)
                    && next.is_some_and(char::is_alphanumeric))
            }
            // Could open an HTML tag, comment or autolink.
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')),
            // Could open a character reference.
            '&' => next.is_some_and(|n| n.is_ascii_alphanumeric() || n == '#'),
            _ => Some(i) == at,
        };
        if escaped {
            out.push('\\');
        }
        out.push(c);
        prev = Some(c);
    }
}

fn is_data_uri(url: &str) -> bool {
    let trimmed = url.trim_start();
    // Use a byte/prefix check so multi-byte characters never panic on a
    // mid-char slice boundary (#88).
    trimmed
        .as_bytes()
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"data:"))
}

/// One string for a `(url, title)` pair that no other pair shares: `-` for no
/// title, else the title's length, `:` and the title, then the URL.
fn reference_key(url: &str, title: Option<&str>) -> String {
    let mut key = String::new();
    match title {
        None => key.push('-'),
        Some(t) => {
            push_usize(&mut key, t.len());
            key.push(':');
            key.push_str(t);
        }
    }
    key.push_str(url);
    key
}

fn record_reference(
    references: &mut References,
    url: &str,
    title: Option<&str>,
    text: &str,
) -> usize {
    let key = reference_key(url, title);
    if let Some(&at) = references.index.get(&key)
        && let Some(existing) = references.defs.get(at)
    {
        return existing.id;
    }
    let id = references.defs.len() + 1;
    let mut clean_text = String::new();
    for word in text.split(is_space).filter(|w| !w.is_empty()) {
        if !clean_text.is_empty() {
            clean_text.push(' ');
        }
        clean_text.push_str(word);
    }
    references.defs.push(RefDef {
        id,
        url: url.to_string(),
        title: title.map(String::from),
        text: clean_text,
    });
    references.index.insert(key, id - 1);
    id
}

/// Close `mark`, whose content starts at byte `from` of the line `out`.
fn push_close<'a, H: Hooks<'a>>(
    out: &mut String,
    mark: Mark<'_>,
    from: usize,
    options: &MarkdownOptions,
    base: Option<&str>,
    references: &mut References,
    hooks: &H,
) {
    let syntax = hooks.syntax();
    match mark {
        Mark::Strong => out.push_str(syntax.strong),
        Mark::Emphasis => out.push_str(syntax.emphasis),
        Mark::Strike => out.push_str("~~"),
        Mark::Link(a) => {
            let raw_href = a.attr("href").unwrap_or("").trim();
            let mut url = match base {
                Some(b) => crate::url::resolve_url(b, raw_href),
                None => raw_href.to_string(),
            };
            if hooks.unlink(out, from, &mut url) {
                return;
            }
            let title = a.attr("title").map(str::trim).filter(|t| !t.is_empty());
            match options.link_style {
                LinkStyle::Inline => {
                    out.push_str("](");
                    push_destination(out, &url);
                    push_title(out, title);
                    out.push(')');
                }
                LinkStyle::Reference => {
                    let id = record_reference(references, &url, title, "");
                    out.push_str("][");
                    push_usize(out, id);
                    out.push(']');
                }
                LinkStyle::Footer => {
                    // The footer entry reads like the inline link: the
                    // content as written (escaped, with its marks and
                    // images), on one line.
                    let text = out.get(from..).unwrap_or("").replace("\\\n", " ");
                    let id = record_reference(references, &url, title, &text);
                    out.push_str(" [");
                    push_usize(out, id);
                    out.push(']');
                }
            }
        }
    }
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

/// A link destination, wrapped in `<…>` when it holds spaces, parentheses or
/// angle brackets. Line breaks and tabs (which browsers strip from URLs) are
/// dropped.
fn push_destination(out: &mut String, url: &str) {
    let pointy = url.chars().any(|c| {
        matches!(c, ' ' | '(' | ')' | '<' | '>')
            || (c.is_ascii_control() && !matches!(c, '\n' | '\r' | '\t'))
    });
    if pointy {
        out.push('<');
    }
    for (i, c) in url.char_indices() {
        match c {
            '\n' | '\r' | '\t' => {}
            '\\' => out.push_str("\\\\"),
            '<' | '>' => {
                out.push('\\');
                out.push(c);
            }
            // CommonMark decodes character references here, and a backslash
            // does not stop it: `&amp;` is the only way to write a literal `&`
            // where one would read as a reference.
            '&' if url.get(i..).is_some_and(starts_char_reference) => out.push_str("&amp;"),
            c => out.push(c),
        }
    }
    if pointy {
        out.push('>');
    }
}

/// Whether `s` starts with a character reference as CommonMark reads one:
/// `&name;` (letters and digits, up to 32 characters, starting with a letter),
/// `&#` and 1–7 digits `;`, or `&#x` and 1–6 hex digits `;`. Whether the name
/// is known does not matter: writing `&amp;` for the `&` is right either way.
fn starts_char_reference(s: &str) -> bool {
    let bytes = s.as_bytes().get(1..).unwrap_or(&[]);
    let (skip, valid, max): (usize, fn(&u8) -> bool, usize) = match bytes {
        [b'#', b'x' | b'X', ..] => (2, u8::is_ascii_hexdigit, 6),
        [b'#', ..] => (1, u8::is_ascii_digit, 7),
        [first, ..] if first.is_ascii_alphabetic() => (0, u8::is_ascii_alphanumeric, 32),
        _ => return false,
    };
    let body = bytes.get(skip..).unwrap_or(&[]);
    let run = body.iter().take_while(|b| valid(b)).count();
    (1..=max).contains(&run) && body.get(run) == Some(&b';')
}

fn push_title(out: &mut String, title: Option<&str>) {
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return;
    };
    out.push_str(" \"");
    for (i, c) in title.char_indices() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '&' if title.get(i..).is_some_and(starts_char_reference) => out.push_str("&amp;"),
            c if is_space(c) => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A GFM table row with at least `width` cells (missing ones left empty).
fn push_row(out: &mut String, cells: &[String], width: usize) {
    out.push('|');
    for i in 0..width.max(cells.len()) {
        match cells.get(i).filter(|c| !c.is_empty()) {
            Some(cell) => {
                out.push(' ');
                out.push_str(cell);
                out.push_str(" |");
            }
            None => out.push_str(" |"),
        }
    }
}

fn longest_run(s: &str, ch: char) -> usize {
    let (mut best, mut run) = (0, 0);
    for c in s.chars() {
        run = if c == ch { run + 1 } else { 0 };
        best = best.max(run);
    }
    best
}

fn push_n(out: &mut String, ch: char, n: usize) {
    for _ in 0..n {
        out.push(ch);
    }
}
