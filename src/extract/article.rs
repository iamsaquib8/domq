//! Reader mode as one result ([`Dom::article`]): the main content with a
//! confidence score, and the article's title, byline, publication date,
//! excerpt, language, word count and reading time.
//!
//! Built from what the crate already computes: [`Dom::main_content`]'s search
//! (and what it measured on the way), [`Dom::metadata`], and two linear scans
//! for a byline and a first paragraph.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::meta::is_link;
use super::readable::{Method, Signals, is_hidden, matches_any, words};
use super::{Metadata, collapse, document_order, has_token, json_ld, non_empty};
use crate::tokens::word_count;
use crate::tree::{Dom, NodeRef};

/// Full marks for length from this much text: non-whitespace characters,
/// about 170 English words.
const FULL_LENGTH: usize = 1000;

/// [`Article::is_probably_readable`]'s threshold.
const READABLE: f64 = 0.5;

/// Reading speed for [`Article::reading_minutes`], in words a minute.
const WORDS_PER_MINUTE: usize = 238;

/// A byline is at most this many characters.
const MAX_BYLINE: usize = 100;

/// An excerpt taken from the text is a paragraph of at least this many
/// characters.
const MIN_EXCERPT: usize = 50;

/// Characters that separate a page title from the site's name.
const SEPARATORS: &[char] = &['|', '-', '–', '—', '·', '•', '\\', '/', '>', '»', '~', ':'];

/// Separators that say "section of a site" rather than "title of a page".
const HIERARCHICAL: &[char] = &['\\', '/', '>', '»'];

/// The article on a page, as reader mode sees it: the main content element
/// ([`Dom::main_content`]) with a confidence score and the reasons for it,
/// and the article's title, byline, date, excerpt, language, word count and
/// reading time. Built by [`Dom::article`].
///
/// # Confidence
///
/// [`confidence`](Article::confidence) says how much the extraction looks
/// like an article's body, from what `main_content` measured while choosing
/// it. It is a heuristic, not a probability:
///
/// ```text
/// confidence = clamp(0.5 × length + 0.3 × paragraphs + 0.2 × share
///                    − 0.2 × boilerplate − 0.2 × links − 0.1 × widened, 0, 1)
/// ```
///
/// where, counting text as `main_content` does (non-whitespace characters of
/// visible text):
///
/// - `length` is the content's text over 1,000 characters (about 170
///   English words), at most 1;
/// - `paragraphs` is the share of its text in paragraphs that scored
///   (25+ characters, at most half of them links);
/// - `share` is its share of the page's text;
/// - `boilerplate` is the share of its text inside boilerplate (navigation,
///   sidebars, comments, …; all of it when the content is itself inside
///   boilerplate);
/// - `links` is the share of its text inside links;
/// - `widened` is 1 when no paragraph container held a tenth of the page's
///   text and `main_content` widened its pick (step 5): a listing, product
///   or other page without an article.
///
/// The weights were chosen on the development split of the WCXB benchmark:
/// there, pages scoring 0.5 or more were extracted with a mean word F1 of
/// 0.84, and pages below 0.5 with 0.39 (0.87 and 0.47 on the held-out test
/// split). `docs/reader-quality.md` has the numbers by score band.
///
/// # Reasons
///
/// [`reasons`](Article::reasons) starts with how the content was found:
///
/// | Reason | Found by |
/// |---|---|
/// | `article-body` | the page's one Schema.org article body (`itemprop="articleBody"`) |
/// | `article-element` | the page's one good `<article>` |
/// | `main-element` | the page's one good `<main>` (or `role="main"`) |
/// | `paragraphs` | the element whose paragraphs scored best |
/// | `boilerplate-paragraphs` | the same, but every paragraph was in boilerplate |
/// | `document` | paragraphs at the top level with no element around them |
///
/// then has one entry for each term that cost a noticeable part of the
/// score: `short` (under 1,000 characters), `few-paragraphs` (under half of
/// the text in paragraphs), `small-share` (under half of the page's text),
/// `boilerplate` (over a tenth of the text in boilerplate), `links` (over a
/// quarter of the text in links) and `widened`.
///
/// ```
/// let html = r#"<html lang="en"><head>
///   <title>Arena trees – Field Notes</title>
///   <meta property="og:site_name" content="Field Notes">
///   <meta property="article:published_time" content="2026-03-14">
/// </head><body>
///   <nav><a href="/">Home</a> <a href="/archive">Archive</a></nav>
///   <article>
///     <h1>Arena trees</h1>
///     <p class="byline">By Maya Lindqvist</p>
///     <p>An arena stores every node of a tree in one vector, and links the nodes
///     by index instead of by pointer, so a whole document is two allocations.</p>
///     <p>Traversal is cheap, removal is a flag, and nothing is reference-counted,
///     which keeps the parser small, fast and entirely safe Rust.</p>
///   </article>
/// </body></html>"#;
/// let dom = domq::parse(html);
/// let article = dom.article().unwrap();
///
/// assert_eq!(article.node.unwrap().tag_name(), Some("article"));
/// assert_eq!(article.title.as_deref(), Some("Arena trees"));
/// assert_eq!(article.byline.as_deref(), Some("Maya Lindqvist"));
/// assert_eq!(article.published.as_deref(), Some("2026-03-14"));
/// assert_eq!(article.lang.as_deref(), Some("en"));
/// assert!(article.excerpt.as_deref().unwrap().starts_with("An arena stores"));
/// assert_eq!(article.reading_minutes, 1);
/// assert_eq!(article.reasons, ["article-element", "short"]);
/// assert!(article.confidence > 0.5 && article.is_probably_readable());
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Article<'a> {
    /// The element holding the article: [`Dom::main_content`]. `None` when
    /// the document itself holds it (paragraphs at the top level, with no
    /// element around them); read the whole document then.
    pub node: Option<NodeRef<'a>>,
    /// How much the content looks like an article's body, from 0 to 1 (see
    /// [Confidence](Article#confidence)).
    pub confidence: f64,
    /// Why the confidence is what it is (see [Reasons](Article#reasons)).
    pub reasons: Vec<&'static str>,
    /// The article's title: the `headline` of the page's JSON-LD article
    /// (unless under half of its words are in the page `<title>`: then it is
    /// usually a description), else `og:title`, else `twitter:title`, else
    /// the page `<title>`, with the site's name taken off. That is the
    /// [`site_name`](Metadata::site_name) when the title starts or ends with
    /// it next to a separator (`|`, `-`, `–`, `—`, `·`, `:`, `/`, `»`, …),
    /// else, for the `<title>`, what follows the last separator, as
    /// Readability does (kept when the rest would be too short to be a
    /// title). Last, when the title is an `<h1>`'s text followed by a
    /// separator and more ("New Zealand - Wikipedia"), it is that `<h1>`'s
    /// text.
    pub title: Option<String>,
    /// Who wrote it: the [`author`](Metadata::author) unless that is a URL,
    /// else the text of the first byline in or above the content: an element
    /// with `rel="author"`, `itemprop="author"` (its `itemprop="name"` when it
    /// has one) or a `class`/`id` word `byline`, `author`, `writtenby` or
    /// `dateline`, else an element whose text starts with "By ". Only text of
    /// at most 100 characters counts, outside navigation, sidebars and
    /// comment sections, and a leading "By" is dropped.
    pub byline: Option<String>,
    /// The publication date as written: the [`published`](Metadata::published)
    /// date, else the `datetime` of the first `<time>` in or above the
    /// content.
    pub published: Option<String>,
    /// A summary: the page's [`description`](Metadata::description), else the
    /// first paragraph (`<p>`) of the content with at least 50 characters,
    /// whitespace collapsed.
    pub excerpt: Option<String>,
    /// The content's language: the `lang` of the content element or of its
    /// nearest ancestor with one (`<html lang>` included), else the page's
    /// [`lang`](Metadata::lang).
    pub lang: Option<String>,
    /// The words in the content's text ([`NodeRef::to_text`]): runs between
    /// whitespace that hold a letter or a digit, with each Chinese or
    /// Japanese character or Korean syllable counted as a word.
    pub word_count: usize,
    /// About how long the content takes to read, in whole minutes (rounded
    /// up): the word count at 238 words a minute, the average silent reading
    /// rate for English non-fiction. A rough guide; at least 1.
    pub reading_minutes: usize,
    /// The page's [`Metadata`] the fields above were read from (site name,
    /// image, canonical URL, …).
    pub metadata: Metadata,
}

impl Article<'_> {
    /// Whether reader mode probably found an article: the
    /// [`confidence`](Article::confidence) is at least 0.5. On WCXB's
    /// development pages, a pipeline that keeps only these drops most failed
    /// extractions (listings, product pages, cookie notices) and few good
    /// ones; see [Confidence](Article#confidence).
    ///
    /// ```
    /// let post = domq::parse(&format!(
    ///     "<body><nav><a href=/>Home</a></nav><article><h1>Notes</h1>{}</article></body>",
    ///     "<p>A paragraph of the article, long enough to count as one.</p>".repeat(20),
    /// ));
    /// assert!(post.article().unwrap().is_probably_readable());
    ///
    /// let listing = domq::parse(&format!(
    ///     "<body><ul>{}</ul><p>We use cookies to improve your experience here.</p></body>",
    ///     "<li><a href=/p>A product name</a> <a href=/c>Add to cart</a></li>".repeat(30),
    /// ));
    /// assert!(!listing.article().unwrap().is_probably_readable());
    /// ```
    pub fn is_probably_readable(&self) -> bool {
        self.confidence >= READABLE
    }
}

impl Dom {
    /// Reader mode in one call: the page's main content
    /// ([`Dom::main_content`]) with a 0–1 confidence that it is an article,
    /// the reasons behind it, and the article's title, byline, publication
    /// date, excerpt, language, word count and reading time. See [`Article`].
    ///
    /// `None` when the page has nothing to read
    /// ([`Dom::has_main_content`] is false: an empty, links-only or garbage
    /// page). Linear in the size of the document: the `main_content` search,
    /// a [`Dom::metadata`] pass and a few scans.
    ///
    /// ```
    /// let dom = domq::parse(
    ///     "<title>Reader mode for a tiny parser | Example Blog</title>\
    ///      <main><p>This release adds reader mode, with a confidence score for every page.</p></main>",
    /// );
    /// let article = dom.article().unwrap();
    /// assert_eq!(article.title.as_deref(), Some("Reader mode for a tiny parser"));
    /// assert_eq!(article.word_count, 12);
    /// assert!(domq::parse("<nav><a href=/>Home</a></nav>").article().is_none());
    /// ```
    pub fn article(&self) -> Option<Article<'_>> {
        let (found, signals) = self.search::<true>();
        let (node, signals) = (found?, signals?);
        let (confidence, reasons) = confidence(&signals, node.is_none());
        let metadata = self.metadata();
        let text = match node {
            Some(n) => n.to_text(),
            None => self.to_text(),
        };
        let word_count = word_count(&text);
        let scan = scan(self, node);
        let published = metadata.published.clone().or(scan.time);
        // Not a bare profile URL (a name with one in brackets is fine).
        let byline = metadata
            .author
            .as_deref()
            .filter(|a| !is_link(a) || a.contains(char::is_whitespace))
            .map(|a| String::from(strip_by(a)))
            .filter(|a| !a.is_empty())
            .or(scan.byline);
        let excerpt = metadata.description.clone().or(scan.paragraph);
        let lang = node
            .and_then(|n| {
                core::iter::once(n)
                    .chain(n.ancestors())
                    .find_map(|a| a.attr("lang").and_then(non_empty))
            })
            .map(String::from)
            .or_else(|| metadata.lang.clone());
        Some(Article {
            node,
            confidence,
            reasons,
            title: title(self, &metadata),
            byline,
            published,
            excerpt,
            lang,
            word_count,
            reading_minutes: word_count.div_ceil(WORDS_PER_MINUTE).max(1),
            metadata,
        })
    }
}

/// The confidence score and its reasons (see [`Article`]).
fn confidence(s: &Signals, document: bool) -> (f64, Vec<&'static str>) {
    let ratio = |part: usize, whole: usize| {
        if whole == 0 {
            0.0
        } else {
            (part as f64 / whole as f64).min(1.0)
        }
    };
    let length = ratio(s.text, FULL_LENGTH);
    let paragraphs = ratio(s.paragraphs, s.text);
    let share = ratio(s.text, s.total);
    let boilerplate = ratio(s.boilerplate, s.text);
    let links = ratio(s.links, s.text);
    let widened = if s.widened { 1.0 } else { 0.0 };
    let score = 0.5 * length + 0.3 * paragraphs + 0.2 * share
        - 0.2 * boilerplate
        - 0.2 * links
        - 0.1 * widened;

    let found = match s.method {
        _ if document => "document",
        Method::ArticleBody => "article-body",
        Method::Article => "article-element",
        Method::Main => "main-element",
        Method::Scored => "paragraphs",
        Method::Boilerplate => "boilerplate-paragraphs",
    };
    let mut reasons = vec![found];
    for (reason, applies) in [
        ("short", length < 1.0),
        ("few-paragraphs", paragraphs < 0.5),
        ("small-share", share < 0.5),
        ("boilerplate", boilerplate > 0.1),
        ("links", links > 0.25),
        ("widened", s.widened),
    ] {
        if applies {
            reasons.push(reason);
        }
    }
    (score.clamp(0.0, 1.0), reasons)
}

/// What [`scan`] found in and above the content.
#[derive(Default)]
struct Scan {
    byline: Option<String>,
    time: Option<String>,
    paragraph: Option<String>,
}

/// One pass in document order over the page up to the end of the content
/// (`None`: the whole document), outside hidden elements, navigation,
/// sidebars and comment sections: the first byline (markup first, then "By
/// …" text), the first `<time datetime>`, and the content's first paragraph
/// of [`MIN_EXCERPT`] characters.
fn scan(dom: &Dom, content: Option<NodeRef<'_>>) -> Scan {
    let noscript = dom.noscript_is_content();
    // The last node of the content, after which nothing is read.
    let end = content.map(|c| c.descendants().last().unwrap_or(c).id());
    let mut skip = vec![false; dom.len()];
    let mut inside = vec![false; dom.len()];
    let mut found = Scan::default();
    let mut by_text: Option<String> = None;
    for node in document_order(dom) {
        let index = node.id().index();
        let parent = node.parent().map(|p| p.id().index());
        let at = |marks: &[bool], i: Option<usize>| i.and_then(|i| marks.get(i).copied());
        let in_content =
            content.is_none_or(|c| c.id() == node.id()) || at(&inside, parent).unwrap_or(false);
        if let Some(slot) = inside.get_mut(index) {
            *slot = in_content;
        }
        let skipped = at(&skip, parent).unwrap_or(false)
            || node
                .tag_name()
                .is_some_and(|tag| is_hidden(node, tag, noscript) || is_aside(node, tag));
        if let Some(slot) = skip.get_mut(index) {
            *slot = skipped;
        }
        if !skipped && let Some(tag) = node.tag_name() {
            if found.byline.is_none() && is_byline(node) {
                found.byline = byline_text(node);
            }
            if by_text.is_none() && starts_with_by(node) {
                by_text = short_text(node).map(|t| String::from(strip_by(&t)));
            }
            if found.time.is_none() && tag == "time" {
                found.time = node.attr("datetime").and_then(non_empty).map(String::from);
            }
            if found.paragraph.is_none() && in_content && tag == "p" {
                let head = collapse(&node.text_head(MIN_EXCERPT));
                if head.chars().filter(|c| !c.is_whitespace()).count() >= MIN_EXCERPT {
                    found.paragraph = Some(collapse(&node.to_text()));
                }
            }
        }
        if Some(node.id()) == end {
            break;
        }
    }
    found.byline = found.byline.or(by_text).filter(|b| !b.is_empty());
    found
}

/// Navigation, a sidebar or a comment section: not where an article's byline,
/// date or first paragraph is.
fn is_aside(node: NodeRef<'_>, tag: &str) -> bool {
    match tag {
        "nav" | "aside" => return true,
        // Their classes describe the page (`has-sidebar`, `comments-open`).
        "html" | "body" | "article" | "main" => return false,
        _ => {}
    }
    if node.attr("role").is_some_and(|r| {
        ["navigation", "complementary", "contentinfo", "dialog"]
            .iter()
            .any(|role| has_token(r, role))
    }) {
        return true;
    }
    [node.attr("class"), node.attr("id")]
        .into_iter()
        .flatten()
        .flat_map(words)
        .any(|w| {
            matches_any(
                w,
                &["comment", "disqus", "sidebar"],
                &["respond", "related"],
            )
        })
}

/// An element marked as a byline: `rel="author"`, `itemprop="author"` or a
/// `class`/`id` word that says so (as Readability looks for them).
fn is_byline(node: NodeRef<'_>) -> bool {
    node.attr("rel").is_some_and(|r| has_token(r, "author"))
        || node
            .attr("itemprop")
            .is_some_and(|p| has_token(p, "author"))
        || [node.attr("class"), node.attr("id")]
            .into_iter()
            .flatten()
            .flat_map(words)
            .any(|w| matches_any(w, &["byline"], &["author", "writtenby", "dateline"]))
}

/// A byline element's text: its `itemprop="name"` when it has one, without
/// a leading "By"; `None` when empty or too long to be a byline.
fn byline_text(node: NodeRef<'_>) -> Option<String> {
    let name = node
        .descendants()
        .take(64)
        .find(|d| d.attr("itemprop").is_some_and(|p| has_token(p, "name")));
    let text = short_text(name.unwrap_or(node))?;
    let text = strip_by(&text);
    (!text.is_empty()).then(|| String::from(text))
}

/// Whether the element's first text says "By" and a name: its first child
/// is text starting with "By " (or "BY ") and a capital letter, or with just
/// "By " (the name in a link or other element after it).
fn starts_with_by(node: NodeRef<'_>) -> bool {
    let Some(text) = node.first_child().and_then(|c| c.text()) else {
        return false;
    };
    let Some(rest) = text
        .trim_start()
        .strip_prefix("By ")
        .or_else(|| text.trim_start().strip_prefix("BY "))
    else {
        return false;
    };
    rest.trim_start()
        .chars()
        .next()
        .is_none_or(char::is_uppercase)
}

/// The element's visible text, collapsed, when it is short enough to be a
/// byline.
fn short_text(node: NodeRef<'_>) -> Option<String> {
    let text = collapse(&node.text_head(MAX_BYLINE + 1));
    (!text.is_empty() && text.chars().count() <= MAX_BYLINE).then_some(text)
}

/// `text` without a leading "By" (any case) and the space or colon after it.
fn strip_by(text: &str) -> &str {
    let trimmed = text.trim();
    match trimmed.get(..2) {
        Some(by) if by.eq_ignore_ascii_case("by") => {
            let rest = trimmed.get(2..).unwrap_or("");
            if rest.starts_with([' ', ':', '\u{a0}']) {
                rest.trim_start_matches([' ', ':', '\u{a0}'])
            } else {
                trimmed
            }
        }
        _ => trimmed,
    }
}

/// [`Article::title`].
fn title(dom: &Dom, meta: &Metadata) -> Option<String> {
    let site = meta.site_name.as_deref();
    let social = |key: &str, pairs: &[(String, String)]| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| collapse(v))
            .filter(|v| !v.is_empty())
    };
    // The first `<title>` not in an `<svg>` (of the first few: each costs a
    // walk up the tree).
    let page = dom
        .find_by_tag("title")
        .take(4)
        .find(|t| !t.ancestors().any(|a| a.tag_name() == Some("svg")))
        .map(|t| collapse(&t.text_content()))
        .filter(|t| !t.is_empty());
    // A JSON-LD headline that is mostly not in the page title is often a
    // description (Wikipedia's is "constitutional monarchy in Oceania").
    let headline = json_ld::fields(&meta.json_ld).headline.filter(|h| {
        page.as_deref().is_none_or(|p| {
            let (shared, all) = shared_words(h, p);
            shared * 2 >= all
        })
    });
    let title = match headline
        .or_else(|| social("og:title", &meta.og))
        .or_else(|| social("twitter:title", &meta.twitter))
    {
        Some(title) => without_site(&title, site).map_or_else(|| title.clone(), String::from),
        None => {
            let page = page.as_deref()?;
            String::from(without_site(page, site).unwrap_or_else(|| without_suffix(page)))
        }
    };
    Some(heading_prefix(dom, &title).unwrap_or(title))
}

/// How many of the words (runs of letters and digits) of `a` are also in
/// `b`, ASCII case-insensitively, and how many words `a` has. At most the
/// first 64 words of each are compared.
fn shared_words(a: &str, b: &str) -> (usize, usize) {
    fn words(s: &str) -> Vec<&str> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .take(64)
            .collect()
    }
    let (ours, theirs) = (words(a), words(b));
    let shared = ours
        .iter()
        .filter(|w| theirs.iter().any(|t| t.eq_ignore_ascii_case(w)))
        .count();
    (shared, ours.len())
}

/// The text of the first `<h1>` (of the first 16) that `title` starts with,
/// followed by a separator between spaces: "New Zealand" for "New Zealand -
/// Wikipedia".
fn heading_prefix(dom: &Dom, title: &str) -> Option<String> {
    dom.find_by_tag("h1").take(16).find_map(|h1| {
        let heading = collapse(&h1.text_head(title.len()));
        let rest = title
            .get(..heading.len())
            .filter(|head| !heading.is_empty() && head.eq_ignore_ascii_case(&heading))
            .and_then(|_| title.get(heading.len()..))?;
        let separated = rest.starts_with(char::is_whitespace)
            && rest
                .trim_start()
                .strip_prefix(|c: char| c != ':' && SEPARATORS.contains(&c))
                .is_some_and(|after| after.starts_with(char::is_whitespace));
        separated.then_some(heading)
    })
}

/// `title` without the site's name at its start or end, next to a
/// separator; `None` when it is not there (or is all there is).
fn without_site<'t>(title: &'t str, site: Option<&str>) -> Option<&'t str> {
    let site = site?.trim();
    if site.is_empty() {
        return None;
    }
    let ends = title
        .len()
        .checked_sub(site.len())
        .and_then(|at| Some((title.get(..at)?, title.get(at..)?)))
        .filter(|(_, tail)| tail.eq_ignore_ascii_case(site))
        .map(|(head, _)| head.trim_end().strip_suffix(SEPARATORS));
    let starts = title
        .get(..site.len())
        .filter(|head| head.eq_ignore_ascii_case(site))
        .and_then(|_| title.get(site.len()..))
        .map(|tail| tail.trim_start().strip_prefix(SEPARATORS));
    let rest = ends.flatten().or(starts.flatten())?.trim();
    (!rest.is_empty()).then_some(rest)
}

/// Readability's cleanup of a page `<title>`: drop what follows the last
/// separator (or, when that leaves under three words, what precedes the
/// first); keep the title as is when the result is four words or fewer,
/// unless the separators were hierarchical (`/`, `»`, …) and only the last
/// part was dropped.
fn without_suffix(title: &str) -> &str {
    // The words, as byte ranges of `title`.
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (at, c) in title.char_indices().chain([(title.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (true, Some(from)) => {
                words.push((from, at));
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    let word = |i: usize| {
        words
            .get(i)
            .and_then(|&(from, to)| title.get(from..to))
            .unwrap_or("")
    };
    let separator = |i: usize| {
        let mut chars = word(i).chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c != ':' && SEPARATORS.contains(&c) => Some(c),
            _ => None,
        }
    };
    let seps: Vec<usize> = (0..words.len())
        .filter(|&i| separator(i).is_some())
        .collect();
    let (Some(&first), Some(&last)) = (seps.first(), seps.last()) else {
        return title;
    };
    let hierarchical = seps
        .iter()
        .any(|&i| separator(i).is_some_and(|c| HIERARCHICAL.contains(&c)));
    // The words from `from` up to `to` (not separators), and their text.
    let part = |from: usize, to: usize| {
        let count = (from..to).filter(|&i| separator(i).is_none()).count();
        let start = words.get(from).map_or(title.len(), |w| w.0);
        let end = to
            .checked_sub(1)
            .and_then(|i| words.get(i))
            .map_or(start, |w| w.1);
        (count, title.get(start..end).unwrap_or(title))
    };
    let (mut kept, mut result) = part(0, last);
    if kept < 3 {
        (kept, result) = part(first + 1, words.len());
    }
    let (all, _) = part(0, words.len());
    if kept <= 4 && (!hierarchical || kept + 1 != all) {
        return title;
    }
    result
}
