//! Comments and replies ([`Dom::comments`]), read apart from the article.
//!
//! Comment systems mark their items in a handful of ways: Schema.org
//! microdata (`itemtype=…/Comment`, `…/Answer`), microformats (`p-comment`),
//! the WordPress and Drupal `comment` class with `comment-N` ids, and the
//! post classes of the big forum engines. A few linear passes find those
//! items, their author, date and text, and how replies nest.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::readable::{is_hidden, matches_any, words};
use super::{collapse, document_order, has_token, non_empty};
use crate::node::NodeKind;
use crate::serialize::walk;
use crate::tags::{self, Display};
use crate::tree::{Dom, NodeRef};

/// An author's name is at most this many characters.
const MAX_AUTHOR: usize = 100;

/// A date written out (not in an attribute) is at most this many characters.
const MAX_DATE: usize = 80;

/// Classes of a post or reply in forum engines: Discourse, XenForo,
/// vBulletin, Invision Community, Flarum, Hacker News and generic
/// `forum-post`s.
const POST_CLASSES: &[&str] = &[
    "topic-post",
    "message--post",
    "ipscomment",
    "commentpost",
    "postbit",
    "postbitlegacy",
    "postcontainer",
    "forum-post",
    "comtr",
];

/// Classes of a comment's text.
const TEXT_CLASSES: &[&str] = &[
    "comment-content",
    "comment-copy",
    "comment_text",
    "commenttext",
    "comment__content",
    "comment__body",
    "comment-message",
    "post-message",
    "cooked",
    "bbwrapper",
    "postcontent",
    "e-content",
    "p-content",
    "commtext",
    "md",
    "ipstype_richtext",
];

/// Classes that often wrap a comment's text together with its author line or
/// actions: used when none of [`TEXT_CLASSES`] is there.
const WRAPPER_CLASSES: &[&str] = &[
    "comment-text",
    "message-body",
    "post-content",
    "post-body",
    "content",
];

/// Classes of a comment's date when written out.
const DATE_CLASSES: &[&str] = &[
    "comment-date",
    "comment-time",
    "comment-metadata",
    "commentmetadata",
    "dt-published",
    "post-date",
    "date",
    "timestamp",
    "time",
    "time-ago",
    "relative-date",
    "age",
];

/// Classes of the parts of a comment that are not its text: actions, avatars,
/// headers.
const CHROME_CLASSES: &[&str] = &[
    "reply",
    "comment-reply-link",
    "reply-link",
    "comment-meta",
    "comment-author",
    "comment-actions",
    "comment-footer",
    "avatar",
    "says",
    "edit-link",
    "vcard",
    "votes",
];

/// A comment or a reply on a page — a blog comment, a forum post, an answer
/// — found by [`Dom::comments`].
///
/// ```
/// let dom = domq::parse(r#"<ol class="comment-list">
///   <li id="comment-7" class="comment">
///     <b class="fn">Jonas</b> <time datetime="2026-03-14T11:02">14 March</time>
///     <div class="comment-content"><p>Great write-up.</p></div>
///   </li>
/// </ol>"#);
/// let comment = &dom.comments()[0];
/// assert_eq!(comment.node.attr("id"), Some("comment-7"));
/// assert_eq!(comment.author.as_deref(), Some("Jonas"));
/// assert_eq!(comment.published.as_deref(), Some("2026-03-14T11:02"));
/// assert_eq!(comment.text, "Great write-up.");
/// assert_eq!((comment.depth, comment.parent), (0, None));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Comment<'a> {
    /// The comment's element (with its replies, when they nest inside it).
    pub node: NodeRef<'a>,
    /// Who wrote it, when the markup says: `itemprop="author"` (its
    /// `itemprop="name"` when it has one), a `fn` or `p-author` class, a
    /// `data-author` attribute, else an element classed `username`, `author`,
    /// `comment-author`, …; at most 100 characters.
    pub author: Option<String>,
    /// When it was written, as the page gives it: a `<time datetime>`, an
    /// `itemprop="datePublished"` (or `dateCreated`) value or a timestamp's
    /// `title`, else the text of an element classed `comment-date`, `date`,
    /// `dt-published`, ….
    pub published: Option<String>,
    /// The comment's readable text ([`NodeRef::to_text`]) without its author
    /// line, date, avatar, actions and replies: its text element
    /// (`itemprop="text"`, `comment-content`, `cooked`, `bbWrapper`, …), else
    /// the rest of its element, whitespace collapsed.
    pub text: String,
    /// How deep the reply is: 0 for a comment on the article, 1 for a reply
    /// to one, and so on. From how comments nest, or for a flat list, from a
    /// WordPress `depth-N` class or an `aria-level`.
    pub depth: usize,
    /// The index, in the list [`Dom::comments`] returns, of the comment this
    /// one replies to: the comment it nests in, or for a flat list the
    /// nearest one before it that is less deep. `None` at depth 0, and for a
    /// reply whose comment is not on the page (a page of a thread).
    pub parent: Option<usize>,
}

/// A possible comment.
struct Candidate<'a> {
    node: NodeRef<'a>,
    /// Marked as a comment by microdata, microformats or a forum class, not
    /// only by a `comment` class or id.
    strong: bool,
    /// Inside a comment section (`#comments`, `.comment-list`, …).
    in_section: bool,
    /// The nearest candidate it is inside.
    within: Option<usize>,
    /// The best author element so far, with its rank (lower is better).
    author: Option<(u8, NodeRef<'a>)>,
    /// A machine-readable date, and an element with the date written out.
    date: Option<&'a str>,
    date_text: Option<NodeRef<'a>>,
    /// The best text element so far, with its rank (lower is better).
    text: Option<(u8, NodeRef<'a>)>,
}

impl Candidate<'_> {
    fn signed(&self) -> bool {
        self.author.is_some() || self.date.is_some() || self.date_text.is_some()
    }
}

impl Dom {
    /// The comments and replies on the page, in document order: blog
    /// comments (WordPress, Drupal, Disqus's markup, microformats), forum
    /// posts (Discourse, XenForo, vBulletin, Invision Community, Flarum),
    /// Q&A answers and their comments (Stack Exchange), and anything marked
    /// with Schema.org's `Comment` or `Answer`, each with its author, date,
    /// text, depth and the comment it replies to, where the markup tells. See
    /// [`Comment`].
    ///
    /// An element is a comment when it is a block (not a `<span>` or a
    /// link: syntax highlighters mark code comments too) and either
    ///
    /// - has `itemtype` Schema.org `Comment` or `Answer`, `itemprop="comment"`,
    ///   or a microformats `p-comment` / `u-comment` class;
    /// - has a forum post class (`topic-post`, `message--post`, `ipsComment`,
    ///   `CommentPost`, `postbit`, `postcontainer`, `forum-post`, `comtr`);
    /// - or has the class `comment` or `comment-item`, an id like
    ///   `comment-123`, or (in Disqus's markup) the class `post`, and is inside
    ///   a comment section (an element whose `class` or `id` has a word
    ///   starting with `comment` or `disqus`) or names an author or a date.
    ///
    /// A comment inside another that names no author and no date is part of
    /// it (its text box, say), not a reply. Hidden elements are skipped, and a
    /// comment with no text is left out. On a forum thread every post is a
    /// comment, the first one too, unless the page marks it as the topic
    /// (Discourse marks it as a Schema.org `DiscussionForumPosting`).
    ///
    /// [`Dom::main_content`] usually leaves comment sections out (they are
    /// boilerplate to it), so the two together give the article and its
    /// discussion as separate documents. Where the main content takes in
    /// comments (a forum thread), remove them first to keep only the rest.
    /// Linear in the size of the document.
    ///
    /// ```
    /// let html = r#"<article><h1>Arena trees</h1>
    ///   <p>An arena stores every node in one vector, and links them by index.</p>
    ///   <p>Traversal is cheap, removal is a flag, and nothing is reference-counted.</p>
    /// </article>
    /// <section id="comments"><ol>
    ///   <li class="comment"><span class="author">Ada</span>
    ///     <div class="comment-content">How do you remove a node?</div>
    ///     <ol class="children"><li class="comment"><span class="author">Maya</span>
    ///       <div class="comment-content">It is unlinked and marked as removed.</div></li></ol>
    ///   </li>
    /// </ol></section>"#;
    /// let mut dom = domq::parse(html);
    /// let comments = dom.comments();
    /// assert_eq!(comments.len(), 2);
    /// assert_eq!(comments[1].author.as_deref(), Some("Maya"));
    /// assert_eq!((comments[1].depth, comments[1].parent), (1, Some(0)));
    /// assert!(!dom.main_content().unwrap().to_text().contains("How do you"));
    ///
    /// // To read a page without its comments at all, remove them first.
    /// let ids: Vec<_> = comments.iter().map(|c| c.node.id()).collect();
    /// for id in ids {
    ///     dom.remove(id);
    /// }
    /// assert!(dom.comments().is_empty());
    /// ```
    pub fn comments(&self) -> Vec<Comment<'_>> {
        let noscript = self.noscript_is_content();
        let order: Vec<NodeRef<'_>> = document_order(self).collect();
        let size = self.len();
        let index = |n: NodeRef<'_>| n.id().index();

        // Pass 1 (pre-order): hidden subtrees, comment sections, candidates,
        // and the nearest candidate each node is in (or is).
        let mut hidden = vec![false; size];
        let mut section = vec![false; size];
        let mut owner: Vec<Option<usize>> = vec![None; size];
        let mut candidates: Vec<Candidate<'_>> = Vec::new();
        for &node in &order {
            let parent = node.parent().map(index);
            let from = |marks: &[bool]| parent.and_then(|p| marks.get(p).copied()).unwrap_or(false);
            let (in_hidden, in_section) = (from(&hidden), from(&section));
            let within = parent.and_then(|p| owner.get(p).copied().flatten());
            let mut own = within;
            let mut is_hidden_here = in_hidden;
            let mut is_section = in_section;
            if let Some(tag) = node.tag_name() {
                is_hidden_here |= is_hidden(node, tag, noscript);
                is_section |= is_comment_section(node);
                if !is_hidden_here && let Some(strong) = marker(node, tag, in_section) {
                    candidates.push(Candidate {
                        node,
                        strong,
                        in_section,
                        within,
                        author: node
                            .attr("data-author")
                            .and_then(non_empty)
                            .map(|_| (0, node)),
                        date: None,
                        date_text: None,
                        text: None,
                    });
                    own = Some(candidates.len() - 1);
                }
            }
            let i = index(node);
            if let Some(slot) = hidden.get_mut(i) {
                *slot = is_hidden_here;
            }
            if let Some(slot) = section.get_mut(i) {
                *slot = is_section;
            }
            if let Some(slot) = owner.get_mut(i) {
                *slot = own;
            }
        }
        if candidates.is_empty() {
            return Vec::new();
        }

        // Pass 2: each candidate's author, date and text elements, from the
        // nodes it holds directly (not those of a candidate inside it).
        for &node in &order {
            let i = index(node);
            let Some(c) = owner.get(i).copied().flatten() else {
                continue;
            };
            if hidden.get(i).copied().unwrap_or(true) || node.tag_name().is_none() {
                continue;
            }
            let Some(cand) = candidates.get_mut(c) else {
                continue;
            };
            if cand.node.id() == node.id() {
                continue;
            }
            cand.author = better(cand.author, author_rank(node).map(|rank| (rank, node)));
            if cand.date.is_none() {
                cand.date = date_value(node);
            }
            if cand.date_text.is_none() && class_has(node, DATE_CLASSES) {
                cand.date_text = Some(node);
            }
            cand.text = better(cand.text, text_rank(node).map(|rank| (rank, node)));
        }

        // Pass 3 (candidates in document order, outer before inner): which
        // are comments. One inside a comment that names no author and no date
        // is part of that comment: its elements go to it.
        let mut item_of: Vec<Option<usize>> = vec![None; candidates.len()];
        let mut keep = vec![false; candidates.len()];
        for c in 0..candidates.len() {
            let Some(cand) = candidates.get(c) else {
                continue;
            };
            let enclosing = cand.within.and_then(|w| item_of.get(w).copied().flatten());
            let kept = match enclosing {
                Some(_) => cand.signed(),
                None => cand.strong || cand.in_section || cand.signed(),
            };
            if let Some(slot) = keep.get_mut(c) {
                *slot = kept;
            }
            if let Some(slot) = item_of.get_mut(c) {
                *slot = if kept { Some(c) } else { enclosing };
            }
            if !kept && let Some(e) = enclosing {
                let (author, date, date_text, text) =
                    (cand.author, cand.date, cand.date_text, cand.text);
                if let Some(target) = candidates.get_mut(e) {
                    target.author = better(target.author, author);
                    target.date = target.date.or(date);
                    target.date_text = target.date_text.or(date_text);
                    target.text = better(target.text, text);
                }
            }
        }
        let is_item = |n: NodeRef<'_>| {
            owner.get(index(n)).copied().flatten().is_some_and(|c| {
                keep.get(c).copied().unwrap_or(false)
                    && candidates
                        .get(c)
                        .is_some_and(|cand| cand.node.id() == n.id())
            })
        };

        // Pass 4 (reverse pre-order): which nodes hold a comment below them;
        // a text element that does is not used whole.
        let mut holds = vec![false; size];
        for &node in order.iter().rev() {
            let below = holds.get(index(node)).copied().unwrap_or(false);
            if (below || is_item(node))
                && let Some(slot) = node.parent().and_then(|p| holds.get_mut(index(p)))
            {
                *slot = true;
            }
        }

        // The comments, with their depth and parent.
        let mut out: Vec<Comment<'_>> = Vec::new();
        let mut position: Vec<Option<usize>> = vec![None; candidates.len()];
        for (c, cand) in candidates.iter().enumerate() {
            if !keep.get(c).copied().unwrap_or(false) {
                continue;
            }
            let text = match cand.text {
                Some((_, t)) if !holds.get(index(t)).copied().unwrap_or(true) => {
                    String::from(t.to_text().trim())
                }
                _ => own_text(cand, &is_item, noscript),
            };
            if text.is_empty() {
                continue;
            }
            let enclosing = cand
                .within
                .and_then(|w| item_of.get(w).copied().flatten())
                .and_then(|e| position.get(e).copied().flatten());
            let (depth, parent) = match enclosing {
                Some(p) => (out.get(p).map_or(0, |p| p.depth + 1), Some(p)),
                None => match marked_depth(cand.node) {
                    // A flat list: the nearest comment before it that is
                    // less deep.
                    Some(depth) if depth > 0 => {
                        let parent = out.iter().rposition(|o| o.depth < depth);
                        (depth, parent)
                    }
                    _ => (0, None),
                },
            };
            if let Some(slot) = position.get_mut(c) {
                *slot = Some(out.len());
            }
            out.push(Comment {
                node: cand.node,
                author: cand.author.and_then(|(_, a)| author_text(a)),
                published: cand
                    .date
                    .map(String::from)
                    .or_else(|| cand.date_text.and_then(short(MAX_DATE))),
                text,
                depth,
                parent,
            });
        }
        out
    }
}

/// Whether `node` is a comment, and if so whether strongly marked
/// (microdata, microformats, a forum class); `None` when it is not one.
fn marker(node: NodeRef<'_>, tag: &str, in_section: bool) -> Option<bool> {
    if !matches!(tags::display(tag), Display::Block | Display::Paragraph) {
        return None;
    }
    let schema = node.attr("itemtype").is_some_and(|t| {
        t.split(|c: char| c.is_ascii_whitespace()).any(|url| {
            let name = url.rsplit(['/', '#']).next().unwrap_or("");
            name.eq_ignore_ascii_case("Comment") || name.eq_ignore_ascii_case("Answer")
        })
    });
    let strong = schema
        || node
            .attr("itemprop")
            .is_some_and(|p| has_token(p, "comment"))
        || class_has(node, &["p-comment", "u-comment"])
        || class_has(node, POST_CLASSES);
    if strong {
        return Some(true);
    }
    let weak = class_has(node, &["comment", "comment-item"])
        || node.attr("id").is_some_and(is_comment_id)
        || (in_section && class_has(node, &["post"]));
    weak.then_some(false)
}

/// An id like `comment-123`, `comment_123` or `comment123`.
fn is_comment_id(id: &str) -> bool {
    let id = id.trim();
    let Some(rest) = id
        .get(..7)
        .filter(|head| head.eq_ignore_ascii_case("comment"))
        .and_then(|_| id.get(7..))
    else {
        return false;
    };
    let digits = rest.strip_prefix(['-', '_']).unwrap_or(rest);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// A comment section: an element whose `class` or `id` has a word starting
/// with `comment` or `disqus`, or Disqus's `post-list`.
fn is_comment_section(node: NodeRef<'_>) -> bool {
    if matches!(node.tag_name(), Some("html" | "body")) {
        return false;
    }
    [node.attr("class"), node.attr("id")]
        .into_iter()
        .flatten()
        .any(|value| {
            words(value).any(|w| matches_any(w, &["comment", "disqus"], &[]))
                || value
                    .split_ascii_whitespace()
                    .any(|t| t.eq_ignore_ascii_case("post-list"))
        })
}

/// Whether `node`'s `class` has one of `names` (ASCII case-insensitive).
fn class_has(node: NodeRef<'_>, names: &[&str]) -> bool {
    node.attr("class").is_some_and(|class| {
        class
            .split_ascii_whitespace()
            .any(|t| names.iter().any(|n| t.eq_ignore_ascii_case(n)))
    })
}

/// How sure `node` is an author's name: 0 for microdata, microformats and
/// vCard names, 1 for user-name classes, 2 for `author` classes; `None` when
/// it is not one.
fn author_rank(node: NodeRef<'_>) -> Option<u8> {
    if node
        .attr("itemprop")
        .is_some_and(|p| has_token(p, "author"))
        || class_has(node, &["fn", "p-author", "u-author"])
    {
        Some(0)
    } else if class_has(
        node,
        &[
            "username",
            "user-name",
            "hnuser",
            "comment-user",
            "author-name",
            "creator",
            "cauthorpane_author",
            "postuser-name",
        ],
    ) {
        Some(1)
    } else if class_has(node, &["author", "comment-author", "post-author", "byline"]) {
        Some(2)
    } else {
        None
    }
}

/// An author element's name: a `data-author` on it, its `itemprop="name"`,
/// or its text; `None` when empty or too long to be a name.
fn author_text(node: NodeRef<'_>) -> Option<String> {
    if let Some(name) = node.attr("data-author").and_then(non_empty) {
        return Some(collapse(name)).filter(|n| n.chars().count() <= MAX_AUTHOR);
    }
    let name = node
        .descendants()
        .take(64)
        .find(|d| d.attr("itemprop").is_some_and(|p| has_token(p, "name")));
    short(MAX_AUTHOR)(name.unwrap_or(node))
}

/// A machine-readable date on `node`: the `datetime` of a `<time>`, the
/// `content` or `datetime` of an `itemprop` date, or the `title` of a
/// relative timestamp ("3 hours ago").
fn date_value(node: NodeRef<'_>) -> Option<&str> {
    let attr = |name: &str| node.attr(name).and_then(non_empty);
    if node.tag_name() == Some("time") {
        return attr("datetime");
    }
    let itemprop = node.attr("itemprop").is_some_and(|p| {
        ["datePublished", "dateCreated", "commentTime", "uploadDate"]
            .iter()
            .any(|d| has_token(p, d))
    });
    if itemprop {
        return attr("content").or_else(|| attr("datetime"));
    }
    let relative = [
        "time-ago",
        "timeago",
        "age",
        "relative-date",
        "relativetime",
        "relativetime-clean",
    ];
    if class_has(node, &relative) {
        // Stack Exchange appends the post's licence to it.
        return attr("title").map(|t| t.split(", License:").next().unwrap_or(t).trim());
    }
    None
}

/// How sure `node` holds a comment's text: 0 for `itemprop="text"` and the
/// text classes of comment systems, 1 for classes that often wrap the text
/// with an author line or actions; `None` when it is neither.
fn text_rank(node: NodeRef<'_>) -> Option<u8> {
    let itemprop = node.attr("itemprop").is_some_and(|p| {
        ["text", "commentText", "articleBody"]
            .iter()
            .any(|t| has_token(p, t))
    });
    if itemprop || class_has(node, TEXT_CLASSES) {
        Some(0)
    } else if class_has(node, WRAPPER_CLASSES) {
        Some(1)
    } else {
        None
    }
}

/// The better ranked of two (rank, element) pairs; the first on a tie.
fn better<'a>(
    current: Option<(u8, NodeRef<'a>)>,
    new: Option<(u8, NodeRef<'a>)>,
) -> Option<(u8, NodeRef<'a>)> {
    match (current, new) {
        (Some(c), Some(n)) if n.0 < c.0 => Some(n),
        (None, n) => n,
        (c, _) => c,
    }
}

/// A depth written on a comment in a flat list: a WordPress `depth-N` class
/// or an `aria-level`, both counting from 1.
fn marked_depth(node: NodeRef<'_>) -> Option<usize> {
    let class = node.attr("class").and_then(|class| {
        class.split_ascii_whitespace().find_map(|t| {
            t.get(..6)
                .filter(|head| head.eq_ignore_ascii_case("depth-"))
                .and_then(|_| t.get(6..))
                .and_then(|n| n.parse::<usize>().ok())
        })
    });
    let level = class.or_else(|| node.attr("aria-level")?.trim().parse::<usize>().ok())?;
    level.checked_sub(1)
}

/// The text of a node, collapsed, when it is at most `max` characters long.
fn short(max: usize) -> impl Fn(NodeRef<'_>) -> Option<String> {
    move |node| {
        let text = collapse(&node.text_head(max + 1));
        (!text.is_empty() && text.chars().count() <= max).then_some(text)
    }
}

/// A comment's text when it has no text element: the text of its element
/// without its replies, author, date, hidden parts, form controls and the
/// chrome around it (avatars, reply links, …), whitespace collapsed.
fn own_text<'a>(
    cand: &Candidate<'a>,
    is_item: &dyn Fn(NodeRef<'a>) -> bool,
    noscript: bool,
) -> String {
    let skipped = [
        cand.author.map(|(_, a)| a.id()),
        cand.date_text.map(|d| d.id()),
    ];
    let mut text = String::new();
    walk(cand.node, |node, enter| {
        if !enter {
            return false;
        }
        match node.kind() {
            NodeKind::Text(t) => {
                text.push_str(t);
                text.push(' ');
                false
            }
            NodeKind::Element { tag } => {
                let root = node.id() == cand.node.id();
                root || !(is_item(node)
                    || skipped.contains(&Some(node.id()))
                    || is_hidden(node, tag, noscript)
                    || matches!(
                        tag,
                        "form" | "button" | "input" | "select" | "textarea" | "time" | "img"
                    )
                    || class_has(node, CHROME_CLASSES))
            }
            _ => false,
        }
    });
    collapse(&text)
}
