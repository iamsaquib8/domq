//! Serialization of the tree.
//!
//! - [`Dom::to_html`](crate::Dom::to_html) / [`NodeRef::to_html`](crate::NodeRef::to_html)
//!   (plus [`inner_html`](crate::NodeRef::inner_html) /
//!   [`outer_html`](crate::NodeRef::outer_html)) re-serialize the tree back to
//!   HTML — always available, zero-dependency.
//! - [`Dom::to_text`](crate::Dom::to_text) / [`NodeRef::to_text`](crate::NodeRef::to_text)
//!   produce readable plain text — always available, zero-dependency.
//! - The default [`markdown`](crate#features) feature adds the zero-dependency
//!   `Dom::to_markdown` / `NodeRef::to_markdown` (CommonMark + GFM tables),
//!   and `to_markdown_chunks` (`chunk.rs`), which splits that Markdown into
//!   heading-aware chunks for retrieval, and `to_markdown_document`
//!   (`frontmatter.rs`), which puts the page's metadata in front of it as
//!   YAML frontmatter.
//! - The default [`json`](crate#features) feature adds the hand-rolled,
//!   zero-dependency [`Dom::to_json`](crate::Dom::to_json).
//! - The optional `serde` feature adds `serde::Serialize` impls that produce the
//!   **same** JSON shape (pinned by a roundtrip test).
//!
//! Every serializer is iterative (an explicit stack, or the link-following
//! `walk` below), so arbitrarily deep trees cannot overflow the call stack.

use alloc::borrow::Cow;
use alloc::string::String;

use crate::tree::NodeRef;

mod html;
mod text;

#[cfg(feature = "markdown")]
mod markdown;

#[cfg(feature = "markdown")]
mod chunk;

#[cfg(feature = "markdown")]
mod frontmatter;

pub use text::TextOptions;

#[cfg(feature = "markdown")]
pub use chunk::Chunk;
#[cfg(feature = "markdown")]
pub use markdown::{HeadingStyle, ImageStyle, LinkStyle, MarkdownOptions};

#[cfg(feature = "json")]
mod json;

#[cfg(feature = "serde")]
mod serde_impl;

/// Whether this document's `<noscript>` elements hold its content: more
/// visible text inside them than outside. True for pages that render with
/// script and ship their content in `<noscript>` for clients without it (a
/// Discourse forum's thread, say); false for the usual "please enable
/// JavaScript" notice next to real content. When true, text, Markdown, link
/// text and reader mode show `<noscript>` content as a browser with scripting
/// off does; otherwise they hide it. One linear pass.
pub(crate) fn noscript_is_content(dom: &crate::tree::Dom) -> bool {
    let (mut inside, mut outside) = (0usize, 0usize);
    let mut depth = 0u32;
    for root in dom.roots() {
        walk(root, |node, enter| match node.kind() {
            crate::node::NodeKind::Element { tag: "noscript" } => {
                if enter {
                    depth += 1;
                } else {
                    depth = depth.saturating_sub(1);
                }
                true
            }
            crate::node::NodeKind::Element { tag } => {
                !(crate::tags::display(tag) == crate::tags::Display::Hidden || node.hides_itself())
            }
            crate::node::NodeKind::Text(t) => {
                let n = t.chars().filter(|c| !is_space(*c)).count();
                if depth > 0 {
                    inside += n;
                } else {
                    outside += n;
                }
                false
            }
            _ => false,
        });
    }
    inside > outside
}

/// Visit `root`'s subtree in document order without recursion, using the
/// tree's parent/sibling links. `f(node, true)` is called on entry and returns
/// whether to descend into the node's children; `f(node, false)` is called on
/// exit, only for nodes that were descended into.
pub(crate) fn walk<'a>(root: NodeRef<'a>, mut f: impl FnMut(NodeRef<'a>, bool) -> bool) {
    let mut cur = root;
    loop {
        if f(cur, true) {
            if let Some(child) = cur.first_child() {
                cur = child;
                continue;
            }
            f(cur, false);
        }
        // `cur` is done: move to its next sibling, closing parents on the way up.
        loop {
            if cur.id() == root.id() {
                return;
            }
            if let Some(next) = cur.next_sibling() {
                cur = next;
                break;
            }
            match cur.parent() {
                Some(parent) => {
                    cur = parent;
                    f(cur, false);
                }
                None => return,
            }
        }
    }
}

/// Remove discretionary line-break markers from readable prose.
pub(crate) fn without_soft_hyphens(text: &str) -> Cow<'_, str> {
    if text.contains('\u{ad}') {
        Cow::Owned(text.replace('\u{ad}', ""))
    } else {
        Cow::Borrowed(text)
    }
}

/// Walk the content of the option a closed `<select>` shows (its first
/// `selected` option, else its first option) with `visit`, as [`walk`] does.
/// The other options are only seen once it opens, so text and Markdown leave
/// them out (a country picker would otherwise be hundreds of lines).
pub(crate) fn shown_option<'a>(
    select: NodeRef<'a>,
    visit: &mut dyn FnMut(NodeRef<'a>, bool) -> bool,
) {
    let mut shown = None;
    for node in select.descendants() {
        if node.tag_name() == Some("option") {
            if node.has_attr("selected") {
                shown = Some(node);
                break;
            }
            shown = shown.or(Some(node));
        }
    }
    let mut child = shown.and_then(|option| option.first_child());
    while let Some(node) = child {
        walk(node, &mut *visit);
        child = node.next_sibling();
    }
}

/// Whitespace that collapses in readable output: HTML's ASCII whitespace plus
/// the no-break space, which reads the same as a space.
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C' | '\u{a0}')
}

/// Drop the one newline that HTML ignores right after a `<pre>` start tag.
pub(crate) fn skip_newline(text: &str) -> &str {
    text.strip_prefix("\r\n")
        .or_else(|| text.strip_prefix(['\n', '\r']))
        .unwrap_or(text)
}

/// Append preformatted text, normalizing `\r\n` and lone `\r` to `\n`.
pub(crate) fn push_verbatim(out: &mut String, text: &str) {
    let mut cr = false;
    for c in text.chars() {
        if c == '\n' && cr {
            cr = false;
            continue;
        }
        cr = c == '\r';
        out.push(if cr { '\n' } else { c });
    }
}
