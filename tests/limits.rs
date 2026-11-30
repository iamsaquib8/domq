//! `parse_with`: each limit of `ParseOptions` stops the tree from growing,
//! the tree stays well-formed, and `Dom::truncated` says so.

use domq::{Dom, NodeKind, NodeRef, ParseOptions, parse, parse_with};
use proptest::prelude::*;

const PAGES: &[&str] = &[
    include_str!("pages/blog.html"),
    include_str!("pages/docs.html"),
    include_str!("pages/messy.html"),
    include_str!("corpus/document.html"),
    include_str!("corpus/end_tags.html"),
    include_str!("corpus/omitted.html"),
    include_str!("corpus/tables.html"),
];

/// What a node is, for comparing trees node by node.
fn describe(node: NodeRef<'_>) -> String {
    match node.kind() {
        NodeKind::Element { tag } => format!("<{tag}>"),
        NodeKind::Text(t) => format!("text {t:?}"),
        NodeKind::Comment(c) => format!("comment {c:?}"),
        NodeKind::Doctype(d) => format!("doctype {d:?}"),
    }
}

fn nodes(dom: &Dom) -> Vec<String> {
    dom.nodes().map(describe).collect()
}

/// How many elements `node` sits in.
fn ancestors(node: NodeRef<'_>) -> usize {
    node.ancestors().count()
}

/// The checks every parsed tree passes: each node reachable once, parent
/// and child links agreeing, and source ranges slicing `src`, nested
/// inside their parent's and in order.
fn assert_well_formed(dom: &Dom, src: &str) {
    let reachable: usize = dom.roots().map(|r| 1 + r.descendants().count()).sum();
    assert_eq!(reachable, dom.len());
    for node in dom.nodes() {
        let range = node.source_range().expect("parsed nodes have ranges");
        assert!(src.get(range.clone()).is_some(), "{range:?}");
        let mut prev = range.start;
        for child in node.children() {
            assert_eq!(child.parent().map(|p| p.id()), Some(node.id()));
            let c = child.source_range().expect("range");
            assert!(
                range.start <= c.start && c.end <= range.end,
                "{c:?} in {range:?}"
            );
            assert!(prev <= c.start, "siblings overlap");
            prev = c.end;
        }
    }
}

#[test]
fn no_limits_is_parse() {
    for page in PAGES {
        let dom = parse_with(page, &ParseOptions::new());
        assert!(!dom.truncated());
        assert_eq!(nodes(&dom), nodes(&parse(page)));
        assert_eq!(dom.to_html(), parse(page).to_html());
        assert_eq!(dom.errors(), parse(page).errors());
    }
}

#[test]
fn max_input_bytes_parses_a_prefix() {
    for page in PAGES {
        for max in [0, 1, 7, 100, page.len() / 2, page.len() - 1, page.len()] {
            let dom = parse_with(page, &ParseOptions::new().max_input_bytes(max));
            let cut = (0..=max).rev().find(|&i| page.is_char_boundary(i)).unwrap();
            assert_eq!(dom.truncated(), cut < page.len(), "{max}");
            assert_eq!(nodes(&dom), nodes(&parse(&page[..cut])), "{max}");
            assert_well_formed(&dom, page);
        }
    }
    // Never in the middle of a character.
    let dom = parse_with("<p>日本</p>", &ParseOptions::new().max_input_bytes(7));
    assert_eq!(dom.to_html(), "<p>日</p>");
}

#[test]
fn max_nodes_keeps_the_first_nodes() {
    for page in PAGES {
        let full = nodes(&parse(page));
        for max in (0..full.len() + 2)
            .step_by(7)
            .chain([full.len() - 1, full.len()])
        {
            let dom = parse_with(page, &ParseOptions::new().max_nodes(max));
            let kept = nodes(&dom);
            // The nodes built are the document's first ones, in order.
            assert_eq!(kept.len(), max.min(full.len()), "{max}");
            assert_eq!(kept[..], full[..kept.len()], "{max}");
            assert_eq!(dom.truncated(), max < full.len(), "{max}");
            assert_well_formed(&dom, page);
        }
    }
}

#[test]
fn a_full_arena_still_takes_end_tags() {
    // Four nodes; the end tags after the fourth still close what is open,
    // so the ranges reach them and nothing is missing.
    let html = "<div><p><b>x</b></p></div>";
    let dom = parse_with(html, &ParseOptions::new().max_nodes(4));
    assert!(!dom.truncated());
    assert_eq!(
        dom.root().and_then(|d| d.source_range()),
        Some(0..html.len())
    );
    // A stray `</p>` would add a `<p>`: that is a node too many.
    let dom = parse_with("<div>x</div></p>", &ParseOptions::new().max_nodes(2));
    assert!(dom.truncated());
    assert_eq!(dom.to_html(), "<div>x</div>");
    assert_eq!(parse("<div>x</div></p>").to_html(), "<div>x</div><p></p>");
}

#[test]
fn max_depth_leaves_out_deeper_elements_whole() {
    let html = format!(
        "{}deep<script>alert(1)</script>{}<p>after</p>",
        "<div>".repeat(1000),
        "</div>".repeat(1000)
    );
    for max in [0, 1, 2, 5, 256, 999] {
        let dom = parse_with(&html, &ParseOptions::new().max_depth(max));
        assert!(dom.truncated());
        let deepest = dom
            .nodes()
            .filter(|n| n.is_element())
            .map(|n| ancestors(n) + 1)
            .max()
            .unwrap_or(0);
        assert_eq!(deepest, max.min(1000));
        assert_eq!(dom.find_by_tag("div").count(), max.min(1000));
        // What is past the limit is gone, script and all; what comes after
        // the deep part is where it belongs.
        let text = dom.to_text();
        assert!(!text.contains("deep") && !text.contains("alert"), "{text}");
        if max > 0 {
            assert_eq!(text, "after");
            assert_eq!(dom.roots().last().and_then(|n| n.tag_name()), Some("p"));
        }
        assert_well_formed(&dom, &html);
    }
    // Deep enough (the script is at depth 1001): the same tree.
    let dom = parse_with(&html, &ParseOptions::new().max_depth(1001));
    assert!(!dom.truncated());
    assert_eq!(nodes(&dom), nodes(&parse(&html)));
}

#[test]
fn max_depth_keeps_text_in_the_deepest_elements() {
    let html = "<section><div hidden>secret</div>kept<!--c--></section>tail";
    let dom = parse_with(html, &ParseOptions::new().max_depth(1));
    assert!(dom.truncated());
    assert_eq!(dom.to_html(), "<section>kept<!--c--></section>tail");
    // Depth 0: no elements, the top-level text stays.
    let dom = parse_with(html, &ParseOptions::new().max_depth(0));
    assert_eq!(dom.to_html(), "tail");
    // Void elements count like any other.
    let dom = parse_with(
        "<p>a<br>b<img src=x></p>",
        &ParseOptions::new().max_depth(1),
    );
    assert_eq!(dom.to_html(), "<p>ab</p>");
    assert!(dom.find_by_tag("img").next().is_none());
}

#[test]
fn unclosed_tags_past_the_depth_limit() {
    // Old pages pile up unclosed inline tags; past the limit their text goes
    // with them, and the page's later blocks are still read.
    let html = format!("<body>{}<p>end</p></body>", "<font>x".repeat(600));
    let dom = parse_with(&html, &ParseOptions::new().max_depth(64));
    assert!(dom.truncated());
    let max = dom.nodes().map(ancestors).max().unwrap_or(0);
    assert!(max <= 64, "{max}");
    assert_well_formed(&dom, &html);
}

#[test]
fn limits_combine() {
    let page = PAGES[0];
    let opts = ParseOptions::new()
        .max_input_bytes(page.len() / 2)
        .max_nodes(40)
        .max_depth(4);
    let dom = parse_with(page, &opts);
    assert!(dom.truncated());
    assert!(dom.len() <= 40);
    assert!(dom.nodes().all(|n| ancestors(n) <= 4));
    assert_well_formed(&dom, page);
}

/// HTML-ish soup, as in `properties.rs`.
fn html_soup() -> impl Strategy<Value = String> {
    let alphabet = vec![
        '<', '>', '/', '=', '"', ' ', '\n', '!', '-', '&', ';', 'a', 'b', 'p', 'l', 'i', 'é',
    ];
    proptest::collection::vec(proptest::sample::select(alphabet), 0..300)
        .prop_map(|v| v.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

    #[test]
    fn budgets_hold_on_any_input(
        s in html_soup(),
        bytes in 0usize..320,
        max_nodes in 0usize..80,
        max_depth in 0usize..8,
    ) {
        let opts = ParseOptions::new().max_input_bytes(bytes).max_nodes(max_nodes).max_depth(max_depth);
        let dom = parse_with(&s, &opts);
        prop_assert!(dom.len() <= max_nodes);
        for node in dom.nodes() {
            // Elements nest at most max_depth deep; text and comments sit
            // in the deepest ones.
            prop_assert!(ancestors(node) <= max_depth);
            prop_assert!(!node.is_element() || ancestors(node) < max_depth);
            prop_assert!(node.source_range().is_some_and(|r| r.end <= bytes.min(s.len())));
        }
        let reachable: usize = dom.roots().map(|r| 1 + r.descendants().count()).sum();
        prop_assert_eq!(reachable, dom.len());
        // Untruncated means the whole tree.
        if !dom.truncated() {
            prop_assert_eq!(nodes(&dom), nodes(&parse(&s)));
        }
        let _ = dom.to_html();
        let _ = dom.to_text();
    }
}
