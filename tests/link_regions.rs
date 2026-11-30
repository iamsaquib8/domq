//! `Dom::link_regions`, `Dom::next_page` and `Dom::prev_page`, measured on
//! a labelled set: pages modelled on a WordPress blog, a phpBB forum
//! thread, a search engine's results and a Shopify collection
//! (`tests/pages/links/`). Every link there carries the region a person
//! would give it in `data-expect` (the classifier never reads it):
//!
//! - `content`: the article, posts, results or products, and the links in
//!   them (titles, inline links, authors, dates, tags, "Add to cart");
//! - `navigation`: menus, tabs, breadcrumbs, skip and "back to top" links;
//! - `header`: the rest of the page header (logo, account, cart, search);
//! - `footer`: everything in the page footer, its menus included;
//! - `sidebar`: widgets, filters and related items beside or below the
//!   content;
//! - `pagination`: previous, next and numbered pages;
//! - `other`: comments links, ads, cookie and newsletter notices, stats.
//!
//! Run with `--nocapture` to see the per-region precision and recall.

use std::collections::BTreeMap;

use domq::{LinkRegion, parse};

const PAGES: &[(&str, &str, &str)] = &[
    (
        "blog",
        include_str!("pages/links/blog.html"),
        "https://fieldnotes.example/page/2/",
    ),
    (
        "forum",
        include_str!("pages/links/forum.html"),
        "https://forum.trailhead.example/viewtopic.php?t=873&start=10",
    ),
    (
        "search",
        include_str!("pages/links/search.html"),
        "https://seekr.example/search?q=arena+allocator+rust&start=10",
    ),
    (
        "shop",
        include_str!("pages/links/shop.html"),
        "https://northbound.example/collections/packs?page=2",
    ),
];

/// `(page, link text, expected, got)` for every link of the labelled set.
fn labelled() -> Vec<(&'static str, String, String, &'static str)> {
    let mut out = Vec::new();
    for &(name, html, base) in PAGES {
        let dom = parse(html);
        for (link, region) in dom.link_regions(Some(base)) {
            let expected = link
                .node
                .attr("data-expect")
                .unwrap_or_else(|| panic!("{name}: link {:?} has no data-expect", link.href));
            out.push((
                name,
                link.text.clone(),
                expected.to_string(),
                region.as_str(),
            ));
        }
    }
    out
}

#[derive(Default, Debug, Clone, Copy)]
struct Counts {
    hit: usize,
    /// Links given this region that have another.
    false_pos: usize,
    /// Links of this region given another.
    missed: usize,
}

impl Counts {
    fn precision(self) -> f64 {
        self.hit as f64 / (self.hit + self.false_pos).max(1) as f64
    }
    fn recall(self) -> f64 {
        self.hit as f64 / (self.hit + self.missed).max(1) as f64
    }
}

#[test]
fn precision_on_the_labelled_set() {
    let links = labelled();
    assert!(links.len() > 150, "{} links", links.len());
    let mut counts: BTreeMap<String, Counts> = BTreeMap::new();
    let mut wrong = Vec::new();
    for (page, text, expected, got) in &links {
        if expected == got {
            counts.entry(expected.clone()).or_default().hit += 1;
        } else {
            counts.entry(got.to_string()).or_default().false_pos += 1;
            counts.entry(expected.clone()).or_default().missed += 1;
            wrong.push(format!("{page}: {text:?} is {expected}, got {got}"));
        }
    }
    let right = links.len() - wrong.len();
    eprintln!("region       precision  recall  links");
    for (region, c) in &counts {
        eprintln!(
            "{region:<12} {:>9.3}  {:>6.3}  {:>5}",
            c.precision(),
            c.recall(),
            c.hit + c.missed
        );
    }
    eprintln!(
        "accuracy {right}/{} = {:.3}",
        links.len(),
        right as f64 / links.len() as f64
    );
    for line in &wrong {
        eprintln!("  {line}");
    }

    let of = |region: &str| counts.get(region).copied().unwrap_or_default();
    // What crawlers filter on: content links, and pagination.
    // Measured when this was written: content 0.971 precision and 1.000
    // recall, pagination 1.000 and 1.000, 187 of 191 links right.
    assert!(of("content").precision() >= 0.95, "{:?}", of("content"));
    assert!(of("content").recall() >= 0.98, "{:?}", of("content"));
    assert!(
        of("pagination").precision() >= 0.99,
        "{:?}",
        of("pagination")
    );
    assert!(of("pagination").recall() >= 0.99, "{:?}", of("pagination"));
    assert!(right * 100 >= links.len() * 95, "{right}/{}", links.len());
}

#[test]
fn next_and_previous_pages() {
    let pages: Vec<(Option<String>, Option<String>)> = PAGES
        .iter()
        .map(|&(_, html, base)| {
            let dom = parse(html);
            (dom.next_page(Some(base)), dom.prev_page(Some(base)))
        })
        .collect();
    let s = |u: &str| Some(u.to_string());
    assert_eq!(
        pages,
        [
            // <link rel=next> and <link rel=prev> in the head.
            (
                s("https://fieldnotes.example/page/3/"),
                s("https://fieldnotes.example/")
            ),
            // rel=next / rel=prev on the pager's arrows.
            (
                s("https://forum.trailhead.example/viewtopic.php?t=873&start=20"),
                s("https://forum.trailhead.example/viewtopic.php?t=873")
            ),
            // "Next" and "Previous" in the pager.
            (
                s("https://seekr.example/search?q=arena+allocator+rust&start=20"),
                s("https://seekr.example/search?q=arena+allocator+rust&start=0")
            ),
            // Icon links with aria-label="Next page" / "Previous page".
            (
                s("https://northbound.example/collections/packs?page=3"),
                s("https://northbound.example/collections/packs?page=1")
            ),
        ]
    );
}

#[test]
fn next_page_signals_in_order() {
    let next = |html: &str| parse(html).next_page(None);
    // <link rel=next> first, then <a rel=next>, then words, then arrows.
    assert_eq!(
        next(r#"<link rel=next href=/l><a rel=next href=/a>x</a><a href=/w>Next</a>"#).as_deref(),
        Some("/l")
    );
    assert_eq!(
        next(r#"<a href=/w>Next</a><a rel="nofollow next" href=/a>x</a>"#).as_deref(),
        Some("/a")
    );
    // Words in a pager beat words elsewhere.
    assert_eq!(
        next(r#"<p><a href=/chapter-2>Next</a></p><div class=pager><a href=/p2>Next</a></div>"#)
            .as_deref(),
        Some("/p2")
    );
    // Arrows only count in a pager; a single arrow beats a double one.
    assert_eq!(next(r#"<a href=/carousel>›</a>"#), None);
    assert_eq!(
        next(r#"<div class=pagination><a href=/last>»</a><a href=/p3>›</a></div>"#).as_deref(),
        Some("/p3")
    );
    assert_eq!(
        next(r#"<div class=pagination><a href=/last>»</a></div>"#).as_deref(),
        Some("/last")
    );
    // A `next` class in a pager.
    assert_eq!(
        next(r#"<ul class=pagination><li class=next><a href=/p3><i class=icon></i></a></ul>"#)
            .as_deref(),
        Some("/p3")
    );
    // Languages, case and arrows around the words.
    for (html, url) in [
        ("<a href=/x>NEXT PAGE »</a>", "/x"),
        ("<a href=/x>Page suivante ›</a>", "/x"),
        ("<a href=/x>Siguiente &gt;</a>", "/x"),
        ("<a href=/x>Nächste Seite</a>", "/x"),
        ("<a href=/x>Следующая →</a>", "/x"),
        ("<a href=/x>次へ</a>", "/x"),
        ("<a href=/x>下一页</a>", "/x"),
        ("<a href=/x>Older posts</a>", "/x"),
        (
            "<a href=/x title='Next page'><img src=arrow.png alt=''></a>",
            "/x",
        ),
    ] {
        assert_eq!(next(html).as_deref(), Some(url), "{html}");
    }
    // Not next: a fragment, a disabled link, more words, other words.
    for html in [
        "<a href='#'>Next</a>",
        "<a href=''>Next</a>",
        "<a href=/x aria-disabled=true>Next</a>",
        "<a href=/x class='next disabled'>Next</a>",
        "<a href=/x>Next steps with arenas</a>",
        "<a href=/x>Previous</a>",
        "<a href=/x>Last</a>",
        "<a href='javascript:next()'>Next</a>",
    ] {
        assert_eq!(next(html), None, "{html}");
    }
}

#[test]
fn prev_page_words() {
    let prev = |html: &str| parse(html).prev_page(None);
    for html in [
        "<a href=/x>« Previous</a>",
        "<a href=/x>Prev</a>",
        "<a href=/x>Newer posts</a>",
        "<a href=/x>Précédent</a>",
        "<a href=/x>Zurück</a>",
        "<a href=/x>前へ</a>",
        "<a href=/x rel=previous>back</a>",
        "<link rel=prev href=/x>",
        "<nav class=pager><a href=/x>‹</a></nav>",
    ] {
        assert_eq!(prev(html).as_deref(), Some("/x"), "{html}");
    }
    assert_eq!(prev("<a href=/x>Next</a>"), None);
}

#[test]
fn regions_follow_landmarks_and_words() {
    let regions = |html: &str| -> Vec<(String, LinkRegion)> {
        parse(html)
            .link_regions(None)
            .into_iter()
            .map(|(l, r)| (l.text, r))
            .collect()
    };
    let article = "<article><p>An arena stores every node in one vector and links them by index, so traversal is cheap.</p>\
         <p>Removal is a flag, and nothing is reference-counted: a whole tree is freed at once.</p>";
    use LinkRegion::*;
    let got = regions(&format!(
        r#"<body class="has-sidebar nav-open">
          <div class="menu-wrapper page"><div class="main">{article}
            <p><a href=/in>in the text</a></p>
            <footer class=entry-footer><a href=/tag>tag</a></footer>
            <div class=share-bar><a href=/share>Share</a></div>
          </article></div></div>
          <aside><nav><a href=/w>widget menu</a></nav><div class=ad><a href=/ad>ad</a></div></aside>
          <footer><nav><a href=/f>footer menu</a></nav></footer>
          <div role=dialog><a href=/c>cookies</a></div>
          <a href=/stray>stray</a>
        </body>"#
    ));
    assert_eq!(
        got,
        [
            ("in the text".to_string(), Content),
            // The article's own footer.
            ("tag".to_string(), Content),
            ("Share".to_string(), Other),
            // A sidebar's menu is the sidebar's; an ad in it stands out.
            ("widget menu".to_string(), Sidebar),
            ("ad".to_string(), Other),
            ("footer menu".to_string(), Footer),
            ("cookies".to_string(), Other),
            ("stray".to_string(), Other),
        ]
    );
    // A page that is all content (no main element to pick).
    assert_eq!(
        regions(
            "<p>Some text that goes on long enough to count as a paragraph, <a href=/a>with a link</a>.</p>"
        ),
        [("with a link".to_string(), Content)]
    );
    // No content at all: links outside landmarks are other.
    assert_eq!(
        regions("<nav><a href=/>Home</a></nav><a href=/x>x</a>"),
        [("Home".to_string(), Navigation), ("x".to_string(), Other)]
    );
}

#[test]
fn same_links_as_links() {
    for &(_, html, base) in PAGES {
        let dom = parse(html);
        let plain: Vec<_> = dom
            .links(Some(base))
            .into_iter()
            .map(|l| (l.url, l.text))
            .collect();
        let classified: Vec<_> = dom
            .link_regions(Some(base))
            .into_iter()
            .map(|(l, _)| (l.url, l.text))
            .collect();
        assert_eq!(plain, classified);
    }
}

#[test]
fn deep_and_odd_documents() {
    let depth = 50_000;
    let html = format!(
        "{}<a href=/deep>Next</a>",
        "<div class=pagination><nav><aside>".repeat(depth / 3)
    );
    let dom = parse(&html);
    let regions = dom.link_regions(None);
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].1, LinkRegion::Pagination);
    assert_eq!(dom.next_page(None).as_deref(), Some("/deep"));
    for html in [
        "",
        "<a href",
        "<link rel=next>",
        "<link rel=next href='  '>",
        "<template><link rel=next href=/t></template>",
        "<svg><link rel=next href=/s></svg>",
        include_str!("pages/messy.html"),
    ] {
        let dom = parse(html);
        let _ = dom.link_regions(Some("https://example.com/"));
        assert_eq!(dom.next_page(None), None, "{html}");
        assert_eq!(dom.prev_page(None), None, "{html}");
    }
}
