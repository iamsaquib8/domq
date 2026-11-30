//! Where links sit on a page ([`Dom::link_regions`]) and which one leads to
//! the next or the previous page ([`Dom::next_page`], [`Dom::prev_page`]).
//!
//! The regions come from the page's landmarks (`<nav>`, `<aside>`,
//! `<header>`, `<footer>`, ARIA roles), the boilerplate words of `class` and
//! `id` that reader mode uses, and reader mode's own winner
//! ([`Dom::main_content`]): one pass in document order after it, so linear
//! in the size of the page.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use super::readable::{matches_any, words};
use super::{Link, collapse, document_order, has_token};
use crate::serialize::{is_space, walk};
use crate::tree::{Dom, NodeRef};
use crate::url::resolve_url;

/// The part of a page a link sits in, as [`Dom::link_regions`] tells.
///
/// ```
/// use domq::LinkRegion;
///
/// assert_eq!(LinkRegion::Content.as_str(), "content");
/// assert_eq!(LinkRegion::Pagination.to_string(), "pagination");
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkRegion {
    /// The page's main content: the article, post, product or list of
    /// results ([`Dom::main_content`], `<main>`), outside any boilerplate
    /// inside it.
    Content,
    /// Site navigation: `<nav>`, `role=navigation`, `menu` or `menubar`,
    /// elements whose `class` or `id` says `nav`, `menu`, `dropdown`,
    /// `breadcrumb`, `toc` or `skip`, and "back to top" links (`#top`). A
    /// header's menus are navigation.
    Navigation,
    /// The page header: a `<header>` that is not inside an `<article>` or
    /// `<main>`, `role=banner`, or a `header` / `masthead` class or id
    /// there (a logo, account and cart links).
    Header,
    /// The page footer: a `<footer>` that is not inside an `<article>` or
    /// `<main>`, `role=contentinfo`, or a `footer` class or id there — its
    /// menus included.
    Footer,
    /// Beside the content: `<aside>`, `role=complementary`, and `sidebar`,
    /// `widget` or `related` classes and ids — the menus and lists in them
    /// included.
    Sidebar,
    /// Pages of a list: links with `rel=next` or `rel=prev`, links whose text
    /// is "Next", "Older posts", "Previous", … (in a dozen languages), and
    /// everything in a pagination container (a `pagination` or `pager`
    /// class or id, a navigation landmark labelled "Pagination" or "Page
    /// navigation").
    Pagination,
    /// Everything else: comments, share bars, ads, cookie and newsletter
    /// boxes, and links outside the main content that are in no landmark.
    Other,
}

impl LinkRegion {
    /// The region's name in lowercase: `"content"`, `"navigation"`,
    /// `"header"`, `"footer"`, `"sidebar"`, `"pagination"` or `"other"` (as
    /// `domq --links --region` takes it).
    ///
    /// ```
    /// assert_eq!(domq::LinkRegion::Navigation.as_str(), "navigation");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            LinkRegion::Content => "content",
            LinkRegion::Navigation => "navigation",
            LinkRegion::Header => "header",
            LinkRegion::Footer => "footer",
            LinkRegion::Sidebar => "sidebar",
            LinkRegion::Pagination => "pagination",
            LinkRegion::Other => "other",
        }
    }
}

impl fmt::Display for LinkRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Dom {
    /// Every link of [`Dom::links`] (the same links, URLs and text, in the
    /// same order), each with the [`LinkRegion`] it sits in: the content
    /// links a crawler or an agent wants, told apart from the menus,
    /// footers, sidebars and pagination around them.
    ///
    /// A link's region is that of its innermost element that has one: the
    /// main content element ([`Dom::main_content`]) and `<main>` are content;
    /// landmarks and ARIA roles (`<nav>`, `<aside>`, a page-level `<header>`
    /// or `<footer>`, `role=navigation`, …) and boilerplate words in `class`
    /// or `id` (those reader mode skips: `nav`, `menu`, `sidebar`,
    /// `footer`, `comment`, `share`, `ad`, …) mark the others; see
    /// [`LinkRegion`] for each. Inside a footer or a sidebar, a menu stays
    /// the footer's or the sidebar's, and everything in a pagination
    /// container is pagination. The elements around the main content are
    /// not judged by their `class` (a page wrapper with `has-sidebar` is not
    /// a sidebar), and `header` and `footer` words inside an `<article>`,
    /// `<main>` or the main content are the article's own. Outside all of
    /// them a link is [`LinkRegion::Other`] — or content, when the document
    /// itself is the content (see [`Dom::has_main_content`]). Pagination
    /// links ([`LinkRegion::Pagination`]) win over the rest.
    ///
    /// On a labelled set of a blog, a forum thread, search results and a
    /// shop category (191 links, `tests/link_regions.rs`), 97% of the links
    /// given [`LinkRegion::Content`] are content and every content link is
    /// found; pagination is exact. It is a heuristic: a page that marks its
    /// regions only with styles (no landmarks, no telling class names) has
    /// fewer regions to find.
    ///
    /// It costs about as much as [`Dom::links`] and [`Dom::main_content`]
    /// together.
    ///
    /// ```
    /// use domq::LinkRegion;
    ///
    /// let dom = domq::parse(r#"
    ///   <header><a href="/">Example</a></header>
    ///   <nav><a href="/blog/">Blog</a> <a href="/about/">About</a></nav>
    ///   <main>
    ///     <article>
    ///       <h1>Arena trees</h1>
    ///       <p>An arena stores every node in <a href="/vec">one vector</a> and links them
    ///          by index, so traversal is cheap and removal is a flag.</p>
    ///       <p>Nothing is reference-counted, and a whole tree is freed at once.</p>
    ///     </article>
    ///     <nav class="pagination"><a href="?page=1">1</a> <a href="?page=3" rel="next">Next</a></nav>
    ///   </main>
    ///   <footer><a href="/privacy">Privacy</a></footer>"#);
    /// let regions: Vec<_> = dom
    ///     .link_regions(None)
    ///     .into_iter()
    ///     .map(|(link, region)| (link.text, region))
    ///     .collect();
    /// assert_eq!(regions, [
    ///     ("Example".to_string(), LinkRegion::Header),
    ///     ("Blog".to_string(), LinkRegion::Navigation),
    ///     ("About".to_string(), LinkRegion::Navigation),
    ///     ("one vector".to_string(), LinkRegion::Content),
    ///     ("1".to_string(), LinkRegion::Pagination),
    ///     ("Next".to_string(), LinkRegion::Pagination),
    ///     ("Privacy".to_string(), LinkRegion::Footer),
    /// ]);
    /// ```
    pub fn link_regions(&self, base: Option<&str>) -> Vec<(Link<'_>, LinkRegion)> {
        let regions = node_regions(self);
        self.links(base)
            .into_iter()
            .map(|link| {
                let around = region_of(&regions, link.node);
                let region = if around == LinkRegion::Pagination
                    || [Direction::Next, Direction::Prev]
                        .into_iter()
                        .any(|dir| has_rel(link.node, dir) || names_page(&link, dir))
                {
                    LinkRegion::Pagination
                } else if matches!(around, LinkRegion::Content | LinkRegion::Other)
                    && link
                        .href
                        .trim_matches(is_space)
                        .eq_ignore_ascii_case("#top")
                {
                    // "Back to top", after each post of a thread.
                    LinkRegion::Navigation
                } else {
                    around
                };
                (link, region)
            })
            .collect()
    }

    /// The URL of the next page of a paginated list (search results, a
    /// forum thread, a blog's older posts, a shop category), resolved like
    /// [`Dom::links`]; `None` when the page shows none.
    ///
    /// The first that applies wins:
    ///
    /// 1. a `<link rel="next" href>` (in the `<head>`, as the page states
    ///    it);
    /// 2. the first link with `rel="next"`;
    /// 3. the first link whose text (or `aria-label` or `title`) says
    ///    "Next", "Next page", "Older posts", "Older entries", "Suivant",
    ///    "Siguiente", "Weiter", "Nächste", "Successivo", "Volgende",
    ///    "Następna", "Следующая", "次へ", "下一页", "다음", … — around arrows
    ///    and in any case — in a pagination container before one elsewhere;
    /// 4. in a pagination container, the first link that is an arrow (`›`,
    ///    `→`, `>`), or has a `next` class or id (or its parent has), then
    ///    one that is `»` (often "last" instead).
    ///
    /// Links to a fragment of the page (`#`), with an empty `href`, or marked
    /// `aria-disabled="true"` or with a `disabled` class (the "Next" of the
    /// last page) are skipped.
    ///
    /// ```
    /// let dom = domq::parse(r#"
    ///   <main><p>Results 11–20 of 95</p></main>
    ///   <ul class="pagination">
    ///     <li><a href="?page=1">‹</a></li> <li><a href="?page=1">1</a></li>
    ///     <li class="active"><span>2</span></li> <li><a href="?page=3">3</a></li>
    ///     <li><a href="?page=3">Next ›</a></li>
    ///   </ul>"#);
    /// let base = Some("https://example.com/search?q=arena&page=2");
    /// assert_eq!(dom.next_page(base).as_deref(), Some("https://example.com/search?page=3"));
    /// assert_eq!(dom.prev_page(base).as_deref(), Some("https://example.com/search?page=1"));
    /// assert_eq!(domq::parse("<a href=/about>About</a>").next_page(None), None);
    /// ```
    pub fn next_page(&self, base: Option<&str>) -> Option<String> {
        self.page_link(base, Direction::Next)
    }

    /// The URL of the previous page of a paginated list, found as
    /// [`Dom::next_page`] finds the next: `<link rel="prev">` (or
    /// `rel="previous"`), a link with that `rel`, a link that says
    /// "Previous", "Prev", "Newer posts", "Précédent", "Anterior", "Zurück",
    /// "Vorige", "Назад", "前へ", "上一页", "이전", …, then an arrow (`‹`, `←`,
    /// `<`, then `«`) in a pagination container.
    ///
    /// ```
    /// let dom = domq::parse(r#"<head><link rel="prev" href="/blog/page/1/"></head>
    ///   <a href="/blog/page/3/">Older posts</a>"#);
    /// let base = Some("https://example.com/blog/page/2/");
    /// assert_eq!(dom.prev_page(base).as_deref(), Some("https://example.com/blog/page/1/"));
    /// assert_eq!(dom.next_page(base).as_deref(), Some("https://example.com/blog/page/3/"));
    /// ```
    pub fn prev_page(&self, base: Option<&str>) -> Option<String> {
        self.page_link(base, Direction::Prev)
    }

    fn page_link(&self, base: Option<&str>, dir: Direction) -> Option<String> {
        let mut head = None;
        for root in self.roots() {
            walk(root, |node, enter| match node.tag_name() {
                _ if !enter || head.is_some() => false,
                Some("link") => {
                    if has_rel(node, dir) {
                        head = node
                            .attr("href")
                            .filter(|h| !h.trim_matches(is_space).is_empty());
                    }
                    false
                }
                Some("template" | "svg" | "math") => false,
                Some(_) => true,
                None => false,
            });
            if head.is_some() {
                break;
            }
        }
        if let Some(href) = head {
            let base = self.base_url(base);
            return Some(resolve_url(base.as_deref().unwrap_or(""), href));
        }

        let regions = node_regions(self);
        let mut best: Option<(u8, Link<'_>)> = None;
        for link in self.links(base) {
            let paginated = region_of(&regions, link.node) == LinkRegion::Pagination;
            let score = page_score(&link, dir, paginated);
            if score > 0 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, link));
            }
        }
        best.map(|(_, link)| link.url)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Next,
    Prev,
}

impl Direction {
    /// The `rel` keywords for this direction.
    fn rels(self) -> &'static [&'static str] {
        match self {
            Direction::Next => &["next"],
            Direction::Prev => &["prev", "previous"],
        }
    }

    /// What a link to this page says, lowercased, without arrows around it.
    fn phrases(self) -> &'static [&'static str] {
        match self {
            Direction::Next => NEXT_PHRASES,
            Direction::Prev => PREV_PHRASES,
        }
    }

    /// Arrows that are the whole text of such a link: single ones first,
    /// then double ones, which often mean "last" or "first" instead.
    fn arrows(self) -> (&'static [&'static str], &'static [&'static str]) {
        match self {
            Direction::Next => (&["›", "→", ">", "❯", "▶", "▸", "⟩", "⇒"], &["»", ">>", "⟫"]),
            Direction::Prev => (&["‹", "←", "<", "❮", "◀", "◂", "⟨", "⇐"], &["«", "<<", "⟪"]),
        }
    }

    /// `class` / `id` words that mark such a link in a pagination container.
    fn words(self) -> &'static [&'static str] {
        match self {
            Direction::Next => &["next", "older"],
            Direction::Prev => &["prev", "previous", "newer"],
        }
    }
}

/// "Next page" in the languages domq's users write in most, lowercased.
const NEXT_PHRASES: &[&str] = &[
    "next",
    "next page",
    "older posts",
    "older entries",
    "older",
    "more results",
    "weiter",
    "nächste",
    "nächste seite",
    "suivant",
    "suivante",
    "page suivante",
    "siguiente",
    "página siguiente",
    "próxima",
    "próximo",
    "próxima página",
    "seguinte",
    "successivo",
    "successiva",
    "pagina successiva",
    "avanti",
    "volgende",
    "volgende pagina",
    "następna",
    "następna strona",
    "dalej",
    "следующая",
    "следующая страница",
    "далее",
    "вперёд",
    "вперед",
    "sonraki",
    "nästa",
    "næste",
    "neste",
    "次へ",
    "次のページ",
    "下一页",
    "下一頁",
    "下页",
    "다음",
    "다음 페이지",
];

/// "Previous page", as [`NEXT_PHRASES`].
const PREV_PHRASES: &[&str] = &[
    "previous",
    "prev",
    "previous page",
    "newer posts",
    "newer entries",
    "newer",
    "zurück",
    "vorherige",
    "vorherige seite",
    "précédent",
    "précédente",
    "page précédente",
    "anterior",
    "página anterior",
    "precedente",
    "pagina precedente",
    "indietro",
    "vorige",
    "vorige pagina",
    "poprzednia",
    "poprzednia strona",
    "wstecz",
    "предыдущая",
    "предыдущая страница",
    "назад",
    "önceki",
    "föregående",
    "forrige",
    "前へ",
    "前のページ",
    "上一页",
    "上一頁",
    "上页",
    "이전",
    "이전 페이지",
];

/// Characters around the words of a pagination link: arrows, separators.
fn is_decoration(c: char) -> bool {
    is_space(c)
        || c.is_whitespace()
        || matches!(
            c,
            '›' | '»'
                | '→'
                | '>'
                | '❯'
                | '▶'
                | '▸'
                | '⟩'
                | '⟫'
                | '⇒'
                | '‹'
                | '«'
                | '←'
                | '<'
                | '❮'
                | '◀'
                | '◂'
                | '⟨'
                | '⟪'
                | '⇐'
                | '|'
                | '·'
                | '•'
                | '…'
                | ':'
                | '-'
                | '–'
                | '—'
        )
}

/// Whether `text` says `dir`'s page in so many words.
fn says(text: &str, dir: Direction) -> bool {
    let words = collapse(text.trim_matches(is_decoration)).to_lowercase();
    !words.is_empty() && dir.phrases().contains(&words.as_str())
}

/// Whether the link's text, `aria-label` or `title` names `dir`'s page.
fn names_page(link: &Link<'_>, dir: Direction) -> bool {
    says(&link.text, dir)
        || ["aria-label", "title"]
            .into_iter()
            .filter_map(|name| link.node.attr(name))
            .any(|value| says(value, dir))
}

/// Whether the element's `rel` names `dir`.
fn has_rel(node: NodeRef<'_>, dir: Direction) -> bool {
    node.attr("rel")
        .is_some_and(|rel| dir.rels().iter().any(|r| has_token(rel, r)))
}

/// How sure we are that `link` leads to `dir`'s page: 0 (not at all) to 5.
fn page_score(link: &Link<'_>, dir: Direction, paginated: bool) -> u8 {
    let href = link.href.trim_matches(is_space);
    let node = link.node;
    let disabled = node
        .attr("aria-disabled")
        .is_some_and(|v| v.trim_matches(is_space).eq_ignore_ascii_case("true"))
        || class_words(node).any(|w| w.eq_ignore_ascii_case("disabled"));
    if href.is_empty() || href.starts_with('#') || disabled {
        return 0;
    }
    if has_rel(node, dir) {
        return 5;
    }
    if names_page(link, dir) {
        return if paginated { 4 } else { 3 };
    }
    if !paginated {
        return 0;
    }
    let text = link.text.trim_matches(is_space);
    let (single, double) = dir.arrows();
    let marked = || {
        core::iter::once(node)
            .chain(node.parent())
            .flat_map(class_words)
            .any(|w| dir.words().iter().any(|d| w.eq_ignore_ascii_case(d)))
    };
    if single.contains(&text) || marked() {
        2
    } else if double.contains(&text) {
        1
    } else {
        0
    }
}

/// The words of an element's `class` and `id`.
fn class_words<'a>(node: NodeRef<'a>) -> impl Iterator<Item = &'a str> {
    node.attr("class")
        .into_iter()
        .chain(node.attr("id"))
        .flat_map(words)
}

/// Class and id words, as prefixes (like reader mode's), by region, in the
/// order they are tried: a `footer-nav` is navigation.
const PAGINATION_WORDS: &[&str] = &["paginat", "pager", "paging"];
const NAVIGATION_WORDS: &[&str] = &["nav", "menu", "dropdown", "breadcrumb", "skip"];
const SIDEBAR_WORDS: &[&str] = &["sidebar", "aside", "widget", "related"];
const HEADER_WORDS: &[&str] = &["header", "masthead"];
const FOOTER_WORDS: &[&str] = &["footer"];
const OTHER_WORDS: &[&str] = &[
    "comment",
    "disqus",
    "respond",
    "share",
    "sharing",
    "social",
    "advert",
    "sponsor",
    "promo",
    "cookie",
    "consent",
    "gdpr",
    "banner",
    "newsletter",
    "subscribe",
    "popup",
    "modal",
];

/// The region of every node, by arena index.
fn node_regions(dom: &Dom) -> Vec<LinkRegion> {
    let (winner, outside) = match dom.search::<false>().0 {
        Some(Some(winner)) => (Some(winner), LinkRegion::Other),
        Some(None) => (None, LinkRegion::Content),
        None => (None, LinkRegion::Other),
    };
    // The main content's ancestors: page wrappers, whose classes say
    // nothing about the links in them.
    let mut around_winner = vec![false; dom.len()];
    for ancestor in winner.iter().flat_map(|w| w.ancestors()) {
        if let Some(slot) = around_winner.get_mut(ancestor.id().index()) {
            *slot = true;
        }
    }
    let mut regions = vec![outside; dom.len()];
    // Inside an `<article>`, `<main>` or the main content, where a header
    // or footer is the article's own.
    let mut sectioned = vec![false; dom.len()];
    for node in document_order(dom) {
        let index = node.id().index();
        let (mut region, mut section) = node.parent().map_or((outside, false), |p| {
            let i = p.id().index();
            (
                regions.get(i).copied().unwrap_or(outside),
                sectioned.get(i).copied().unwrap_or(false),
            )
        });
        if let Some(tag) = node.tag_name() {
            if winner.is_some_and(|w| w.id() == node.id()) {
                region = LinkRegion::Content;
                section = true;
            } else {
                let by_class = !around_winner.get(index).copied().unwrap_or(false);
                if let Some(own) = own_region(node, tag, section, by_class)
                    && !keeps(region, own)
                {
                    region = own;
                }
                if matches!(tag, "article" | "main") || has_role(node, "main") {
                    section = true;
                }
            }
        }
        if let Some(slot) = regions.get_mut(index) {
            *slot = region;
        }
        if let Some(slot) = sectioned.get_mut(index) {
            *slot = section;
        }
    }
    regions
}

/// Whether an element inside `outer` stays in it although it marks `inner`
/// by itself: everything in a pagination container is pagination (a
/// WordPress pager holds a `nav-links` element), and the menus, widgets and
/// lists of a footer or a sidebar are still the footer's or the sidebar's.
/// Content, pagination and boilerplate (an ad in a sidebar) still stand out.
fn keeps(outer: LinkRegion, inner: LinkRegion) -> bool {
    use LinkRegion::{Footer, Header, Navigation, Pagination, Sidebar};
    outer == Pagination
        || (matches!(outer, Footer | Sidebar)
            && matches!(inner, Navigation | Header | Footer | Sidebar))
}

fn region_of(regions: &[LinkRegion], node: NodeRef<'_>) -> LinkRegion {
    regions
        .get(node.id().index())
        .copied()
        .unwrap_or(LinkRegion::Other)
}

fn has_role(node: NodeRef<'_>, role: &str) -> bool {
    node.attr("role").is_some_and(|r| has_token(r, role))
}

/// The region an element marks by itself, if any. `section`: it is inside
/// an `<article>`, `<main>` or the main content; `by_class`: its `class` and
/// `id` count (not for the main content's ancestors).
fn own_region(node: NodeRef<'_>, tag: &str, section: bool, by_class: bool) -> Option<LinkRegion> {
    if matches!(tag, "html" | "body") {
        return None;
    }
    let navigation = tag == "nav"
        || ["navigation", "menu", "menubar"]
            .iter()
            .any(|r| has_role(node, r));
    if (navigation && labelled_pagination(node))
        || (by_class && class_words(node).any(|w| matches_any(w, PAGINATION_WORDS, &[])))
    {
        return Some(LinkRegion::Pagination);
    }
    if let Some(role) = node.attr("role") {
        let landmark = [
            ("main", LinkRegion::Content),
            ("navigation", LinkRegion::Navigation),
            ("menu", LinkRegion::Navigation),
            ("menubar", LinkRegion::Navigation),
            ("complementary", LinkRegion::Sidebar),
            ("banner", LinkRegion::Header),
            ("contentinfo", LinkRegion::Footer),
            ("dialog", LinkRegion::Other),
            ("alertdialog", LinkRegion::Other),
        ]
        .into_iter()
        .find(|(name, _)| has_token(role, name));
        if let Some((_, region)) = landmark {
            return Some(region);
        }
    }
    match tag {
        "main" => return Some(LinkRegion::Content),
        "nav" => return Some(LinkRegion::Navigation),
        "aside" => return Some(LinkRegion::Sidebar),
        "header" if !section => return Some(LinkRegion::Header),
        "footer" if !section => return Some(LinkRegion::Footer),
        _ => {}
    }
    if !by_class {
        return None;
    }
    let has = |prefixes: &[&str], exact: &[&str]| {
        class_words(node).any(|w| matches_any(w, prefixes, exact))
    };
    if has(NAVIGATION_WORDS, &["toc"]) {
        Some(LinkRegion::Navigation)
    } else if has(SIDEBAR_WORDS, &[]) {
        Some(LinkRegion::Sidebar)
    } else if !section && has(HEADER_WORDS, &[]) {
        Some(LinkRegion::Header)
    } else if !section && has(FOOTER_WORDS, &[]) {
        Some(LinkRegion::Footer)
    } else if has(OTHER_WORDS, &["ad", "ads"]) {
        Some(LinkRegion::Other)
    } else {
        None
    }
}

/// A navigation landmark labelled as pagination: "Pagination", "Pager",
/// "Page navigation", "Pages".
fn labelled_pagination(node: NodeRef<'_>) -> bool {
    node.attr("aria-label").is_some_and(|label| {
        let label = collapse(label).to_lowercase();
        words(&label).any(|w| matches_any(w, PAGINATION_WORDS, &[]))
            || matches!(
                label.as_str(),
                "page navigation" | "pages" | "page" | "page numbers"
            )
    })
}
