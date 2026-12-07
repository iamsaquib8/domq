//! Tests for the editing API: removing, attributes, text, renaming, parsed
//! fragments, creating and moving nodes, wrap/unwrap — and the invariants
//! every edit must keep (document order, detached flags, top-level links).

use domq::{Dom, NodeId, parse};

/// The document's node ids by following links from the roots — the reference
/// that `Dom::nodes()` must agree with after any edit.
fn walk(dom: &Dom) -> Vec<NodeId> {
    let mut out = Vec::new();
    for r in dom.roots() {
        out.push(r.id());
        out.extend(r.descendants().map(|d| d.id()));
    }
    out
}

/// `nodes()` is the link walk, links are symmetric, top-level nodes are
/// linked siblings, and `is_detached` is set on exactly those of `extra` (and
/// their subtrees) that the walk does not reach.
fn assert_consistent(dom: &Dom, extra: &[NodeId]) {
    let walked = walk(dom);
    let listed: Vec<_> = dom.nodes().map(|n| n.id()).collect();
    assert_eq!(listed, walked, "nodes() must be document order");
    #[cfg(feature = "query")]
    {
        let selected: Vec<_> = dom.select("*").map(|n| n.id()).collect();
        let elements: Vec<_> = dom
            .nodes()
            .filter(|n| n.is_element())
            .map(|n| n.id())
            .collect();
        assert_eq!(selected, elements);
    }
    let mut all = walked.clone();
    for &id in extra {
        let n = dom.get(id).unwrap();
        all.push(id);
        all.extend(n.descendants().map(|d| d.id()));
    }
    for &id in &all {
        let n = dom.get(id).unwrap();
        assert_eq!(
            n.is_detached(),
            !walked.contains(&id),
            "detached flag of {id:?}"
        );
        for c in n.children() {
            assert_eq!(c.parent().map(|p| p.id()), Some(id));
        }
        if let Some(next) = n.next_sibling() {
            assert_eq!(next.prev_sibling().map(|p| p.id()), Some(id));
        }
        if let Some(prev) = n.prev_sibling() {
            assert_eq!(prev.next_sibling().map(|p| p.id()), Some(id));
        }
        if n.is_detached() && n.parent().is_none() {
            assert!(n.prev_sibling().is_none() && n.next_sibling().is_none());
        }
    }
    let mut prev: Option<NodeId> = None;
    for r in dom.roots() {
        assert!(r.parent().is_none() && !r.is_detached());
        assert_eq!(r.prev_sibling().map(|p| p.id()), prev);
        prev = Some(r.id());
    }
    assert_eq!(
        dom.root().map(|r| r.id()),
        dom.roots().next().map(|r| r.id())
    );
}

/// An id past the end of `dom`'s arena (from a bigger document).
fn unknown_id(dom: &Dom) -> NodeId {
    let bigger = parse(&"<i></i>".repeat(dom.len() + 2));
    bigger.nodes().last().unwrap().id()
}

fn tag_ids(dom: &Dom, tag: &str) -> Vec<NodeId> {
    dom.find_by_tag(tag).map(|n| n.id()).collect()
}

fn texts(dom: &Dom) -> Vec<&str> {
    dom.nodes().filter_map(|n| n.text()).collect()
}

#[test]
fn remove_unlinks_subtree_everywhere() {
    let mut dom = parse("<ul><li>a</li><li class=x>b <b>bold</b></li><li>c</li></ul>");
    let x = dom.find_by_class("x").next().unwrap().id();
    dom.remove(x);

    assert_eq!(dom.to_html(), "<ul><li>a</li><li>c</li></ul>");
    assert_eq!(dom.find_by_tag("li").count(), 2);
    assert_eq!(dom.find_by_tag("b").count(), 0);
    assert_eq!(dom.nodes().filter(|n| n.is_text()).count(), 2);

    let ul = dom.root().unwrap();
    let kids: Vec<_> = ul.children().map(|c| c.text_content()).collect();
    assert_eq!(kids, ["a", "c"]);
    assert_eq!(
        ul.last_child()
            .unwrap()
            .prev_sibling()
            .unwrap()
            .text_content(),
        "a"
    );

    // The removed node is still a valid, serializable handle.
    assert_eq!(
        dom.get(x).unwrap().to_html(),
        r#"<li class="x">b <b>bold</b></li>"#
    );
    assert!(dom.get(x).unwrap().parent().is_none());

    // Idempotent.
    dom.remove(x);
    assert_eq!(dom.to_html(), "<ul><li>a</li><li>c</li></ul>");
}

#[test]
fn remove_first_last_and_only_children() {
    let mut dom = parse("<div><i>1</i><i>2</i><i>3</i></div>");
    let ids: Vec<_> = dom.find_by_tag("i").map(|n| n.id()).collect();
    dom.remove(ids[0]);
    assert_eq!(dom.to_html(), "<div><i>2</i><i>3</i></div>");
    dom.remove(ids[2]);
    assert_eq!(dom.to_html(), "<div><i>2</i></div>");
    dom.remove(ids[1]);
    assert_eq!(dom.to_html(), "<div></div>");
    let div = dom.root().unwrap();
    assert!(div.first_child().is_none() && div.last_child().is_none());
}

#[test]
fn remove_top_level_nodes() {
    let mut dom = parse("<p>a</p><p>b</p><p>c</p>");
    let b = dom.find_by_tag("p").nth(1).unwrap().id();
    dom.remove(b);
    assert_eq!(dom.to_html(), "<p>a</p><p>c</p>");
    assert_eq!(dom.roots().count(), 2);
    let first = dom.root().unwrap();
    assert_eq!(first.next_sibling().unwrap().text_content(), "c");
}

#[test]
fn top_level_nodes_are_siblings() {
    let dom = parse("<!doctype html><p>a</p>text<p>b</p>");
    let roots: Vec<_> = dom.roots().collect();
    assert_eq!(roots.len(), 4);
    for pair in roots.windows(2) {
        assert_eq!(pair[0].next_sibling().map(|n| n.id()), Some(pair[1].id()));
        assert_eq!(pair[1].prev_sibling().map(|n| n.id()), Some(pair[0].id()));
    }
    // Serializing one root must not run into its siblings.
    assert_eq!(roots[1].to_html(), "<p>a</p>");
    assert_eq!(roots[1].to_text(), "a");
    assert_eq!(roots[1].descendants().count(), 1);
    #[cfg(feature = "markdown")]
    assert_eq!(roots[1].to_markdown(), "a");
    #[cfg(feature = "json")]
    assert_eq!(
        roots[1].to_json(),
        r#"{"type":"element","tag":"p","attrs":{},"children":[{"type":"text","value":"a"}]}"#
    );
}

#[test]
fn set_and_remove_attributes() {
    let mut dom = parse("<img SRC=a.png alt=''>");
    let img = dom.root().unwrap().id();
    dom.set_attr(img, "src", "b.png");
    dom.set_attr(img, "Loading", "lazy");
    assert_eq!(dom.to_html(), r#"<img src="b.png" alt="" loading="lazy">"#);
    assert_eq!(dom.root().unwrap().attr("loading"), Some("lazy"));

    dom.remove_attr(img, "ALT");
    assert_eq!(dom.to_html(), r#"<img src="b.png" loading="lazy">"#);
    dom.remove_attr(img, "missing");
    assert_eq!(dom.to_html(), r#"<img src="b.png" loading="lazy">"#);
}

#[test]
fn attr_and_has_attr_are_ascii_case_insensitive() {
    let dom = parse("<a HREF=/x Data-Id=7>x</a>");
    let a = dom.root().unwrap();
    assert_eq!(a.attr("HREF"), Some("/x"));
    assert_eq!(a.attr("href"), Some("/x"));
    assert!(a.has_attr("Data-Id"));
    assert!(a.has_attr("data-id"));
    assert_eq!(a.attr("DATA-ID"), Some("7"));
    assert!(!a.has_attr("missing"));
}

#[test]
fn attr_lookup_folds_edited_and_duplicate_names() {
    let mut dom = parse("<p ID=a id=b>x</p>");
    let p = dom.root().unwrap().id();
    // The first of two duplicates wins, whatever case it is looked up in.
    assert_eq!(dom.get(p).unwrap().attr("Id"), Some("a"));
    // `set_attr` stores the name lower-cased, so any case finds it again.
    dom.set_attr(p, "Data-Mixed", "1");
    dom.set_attr(p, "DATA-MIXED", "2");
    let node = dom.get(p).unwrap();
    assert_eq!(node.attr("data-mixed"), Some("2"));
    assert_eq!(node.attr("dAtA-mIxEd"), Some("2"));
    assert!(node.has_attr("DATA-mixed"));
    assert_eq!(dom.to_html(), r#"<p id="a" id="b" data-mixed="2">x</p>"#);
    #[cfg(feature = "query")]
    {
        // Selectors and lookups agree.
        assert_eq!(dom.select("[DATA-MIXED='2']").count(), 1);
    }
    // Non-elements have no attributes, in any case.
    let dom = parse("text");
    let t = dom.root().unwrap();
    assert_eq!(t.attr("ID"), None);
    assert!(!t.has_attr("ID"));
}

#[test]
fn attr_lookup_folds_ascii_only() {
    // A non-ASCII name must not panic, and only its ASCII letters fold: the
    // parser stores `data-É` as `data-É`, so `data-é` is a different name.
    let mut dom = parse("<p DATA-É=1 データ=2 data-ß=3>x</p>");
    let p = dom.root().unwrap().id();
    let node = dom.get(p).unwrap();
    assert_eq!(node.attr("data-É"), Some("1"));
    assert_eq!(node.attr("DATA-É"), Some("1"));
    assert_eq!(node.attr("data-é"), None);
    assert!(!node.has_attr("data-é"));
    assert_eq!(node.attr("データ"), Some("2"));
    assert_eq!(node.attr("data-ß"), Some("3"));
    assert_eq!(node.attr("data-ẞ"), None);
    assert_eq!(node.attr("data-SS"), None);
    // Same for names built through the editing API.
    dom.set_attr(p, "Ünï", "4");
    let node = dom.get(p).unwrap();
    assert_eq!(node.attr("Ünï"), Some("4"));
    assert_eq!(node.attr("ünï"), None);
    // Odd lookups just miss.
    assert_eq!(node.attr(""), None);
    assert!(!node.has_attr("\u{0}"));
    assert!(!node.has_attr("\u{1F600}"));
}

#[test]
fn attribute_edits_ignore_non_elements() {
    let mut dom = parse("text");
    let t = dom.root().unwrap().id();
    dom.set_attr(t, "a", "b");
    dom.remove_attr(t, "a");
    assert_eq!(dom.to_html(), "text");
}

#[cfg(feature = "query")]
#[test]
fn select_skips_removed_nodes_and_sees_sibling_roots() {
    let mut dom = parse("<li>a</li><li>b</li><li>c</li>");
    assert_eq!(dom.select("li + li").count(), 2);
    assert_eq!(dom.select("li:first-child").count(), 1);
    assert_eq!(
        dom.select_first("li:last-child").unwrap().text_content(),
        "c"
    );

    let ids: Vec<_> = dom.select("li:nth-child(2)").map(|n| n.id()).collect();
    for id in ids {
        dom.remove(id);
    }
    let left: Vec<_> = dom.select("li").map(|n| n.text_content()).collect();
    assert_eq!(left, ["a", "c"]);
    assert_eq!(dom.select("li + li").count(), 1);
}

#[test]
fn removing_nested_chains_is_linear() {
    // Ancestors first, like `domq -r div`: each later remove() hits an
    // already-detached node and must not re-walk its subtree.
    let html = "<div>".repeat(20_000);
    let mut dom = parse(&html);
    let ids: Vec<_> = dom.find_by_tag("div").map(|n| n.id()).collect();
    let start = std::time::Instant::now();
    for id in ids {
        dom.remove(id);
    }
    assert!(start.elapsed().as_secs() < 2, "took {:?}", start.elapsed());
    assert_eq!(dom.nodes().count(), 0);
    assert_eq!(dom.roots().count(), 0);

    // Many top-level removals don't shift the roots vector each time.
    let mut dom = parse(&"<p>x</p>".repeat(50_000));
    let ids: Vec<_> = dom.find_by_tag("p").map(|n| n.id()).collect();
    let start = std::time::Instant::now();
    for id in ids.iter().step_by(2) {
        dom.remove(*id);
    }
    assert!(start.elapsed().as_secs() < 2, "took {:?}", start.elapsed());
    assert_eq!(dom.roots().count(), 25_000);
    assert_eq!(dom.root().map(|r| r.id()), Some(ids[1]));
}

#[test]
fn debug_output_survives_deep_nesting() {
    let dom = parse(&"<b>".repeat(100_000));
    let s = format!("{dom:?}");
    assert!(s.contains('…'));
}

// --- set_text ------------------------------------------------------------

#[test]
fn set_text_on_text_and_elements() {
    let mut dom = parse("<div><p>old <b>bold</b> tail</p><br><!--c--></div>");
    let p = tag_ids(&dom, "p")[0];
    let b = tag_ids(&dom, "b")[0];
    dom.set_text(p, "new <text> & more");
    assert_eq!(
        dom.to_html(),
        "<div><p>new &lt;text&gt; &amp; more</p><br><!--c--></div>"
    );
    // The old children are detached, not visible anywhere.
    assert!(dom.get(b).unwrap().is_detached());
    assert!(tag_ids(&dom, "b").is_empty());
    assert_eq!(dom.get(p).unwrap().children().count(), 1);
    assert_consistent(&dom, &[b]);

    // Text node: content replaced in place (same id).
    let t = dom.get(p).unwrap().first_child().unwrap().id();
    dom.set_text(t, "again");
    assert_eq!(dom.get(p).unwrap().first_child().unwrap().id(), t);
    assert_eq!(dom.get(t).unwrap().text(), Some("again"));

    // Empty text empties an element.
    dom.set_text(p, "");
    assert_eq!(dom.get(p).unwrap().children().count(), 0);

    // Void elements, comments: no-ops.
    let br = tag_ids(&dom, "br")[0];
    dom.set_text(br, "x");
    let comment = dom.nodes().find(|n| n.comment().is_some()).unwrap().id();
    dom.set_text(comment, "x");
    assert_eq!(dom.to_html(), "<div><p></p><br><!--c--></div>");
    assert_consistent(&dom, &[b, t]);
}

#[test]
fn set_text_on_script_stays_raw() {
    let mut dom = parse("<script>old()</script>");
    let s = dom.root().unwrap().id();
    dom.set_text(s, "if (a < b) go()");
    assert_eq!(dom.to_html(), "<script>if (a < b) go()</script>");
}

/// The tag names of `html` re-parsed, in document order.
fn reparsed_tags(html: &str) -> Vec<String> {
    parse(html)
        .nodes()
        .filter_map(|n| n.tag_name().map(str::to_string))
        .collect()
}

#[test]
fn set_text_cannot_close_a_script_or_style_early() {
    let mut dom = parse("<script>var a=1</script><p>ok</p>");
    let s = dom.root().unwrap().id();
    dom.set_text(s, "x</script><img src=x onerror=alert(1)><script>");
    let html = dom.to_html();
    assert_eq!(
        html,
        "<script>x<\\/script><img src=x onerror=alert(1)><script></script><p>ok</p>"
    );
    assert_eq!(reparsed_tags(&html), ["script", "p"]);
    let reparsed = parse(&html);
    let script = reparsed.root().unwrap();
    assert_eq!(script.children().count(), 1);
    assert_eq!(
        script.text_content(),
        "x<\\/script><img src=x onerror=alert(1)><script>"
    );

    // ASCII case-insensitive, any end-tag delimiter; other names and
    // non-delimited names are left alone.
    dom.set_text(s, "a</SCRIPT >b</Script/c</script\td</scriptx></style></");
    assert_eq!(
        dom.get(s).unwrap().to_html(),
        "<script>a<\\/SCRIPT >b<\\/Script/c<\\/script\td</scriptx></style></</script>"
    );
    // The serializer, not set_text, does it: the text itself is unchanged.
    assert_eq!(
        dom.get(s).unwrap().text_content(),
        "a</SCRIPT >b</Script/c</script\td</scriptx></style></"
    );

    // create_text + append_child into a <style>.
    let mut dom = parse("<style></style>");
    let st = dom.root().unwrap().id();
    let t = dom.create_text("</style><b>bold</b>");
    assert!(dom.append_child(st, t));
    assert_eq!(dom.to_html(), "<style><\\/style><b>bold</b></style>");
    assert_eq!(reparsed_tags(&dom.to_html()), ["style"]);
    // inner_html is the content to_html writes.
    assert_eq!(dom.root().unwrap().inner_html(), "<\\/style><b>bold</b>");
    // A text node's own HTML is its text, raw in a <style>.
    assert_eq!(dom.get(t).unwrap().to_html(), "</style><b>bold</b>");
}

#[test]
fn nothing_moved_into_a_raw_text_element_closes_it_early() {
    // An end tag split across two text nodes.
    let mut dom = parse("<script></script>");
    let s = dom.root().unwrap().id();
    let a = dom.create_text("x<");
    let b = dom.create_text("/script><img src=x onerror=alert(1)>");
    dom.append_child(s, a);
    dom.append_child(s, b);
    assert_eq!(
        dom.to_html(),
        "<script>x<\\/script><img src=x onerror=alert(1)></script>"
    );
    assert_eq!(reparsed_tags(&dom.to_html()), ["script"]);

    // A parsed comment moved into a script.
    let mut dom = parse("<p><!--</script><img src=x onerror=alert(1)>--></p><script></script>");
    let c = dom.nodes().find(|n| n.comment().is_some()).unwrap().id();
    let s = tag_ids(&dom, "script")[0];
    assert!(dom.append_child(s, c));
    assert_eq!(reparsed_tags(&dom.to_html()), ["p", "script"]);

    // An element whose attribute value holds the end tag. Element children
    // of a raw-text element come back as text, but never as live markup.
    let mut dom = parse("<style></style>");
    let st = dom.root().unwrap().id();
    dom.append_html(st, "<b title='</style><img src=x onerror=alert(1)>'>b</b>");
    assert_eq!(reparsed_tags(&dom.to_html()), ["style"]);
    assert_eq!(
        dom.root().unwrap().inner_html(),
        r#"<b title="<\/style><img src=x onerror=alert(1)>">b</b>"#
    );

    // <textarea> and <title> also end only at their end tag; their text is
    // escaped, but elements and comments moved in are not.
    let mut dom = parse("<textarea></textarea><title></title>");
    let ta = tag_ids(&dom, "textarea")[0];
    let title = tag_ids(&dom, "title")[0];
    dom.append_html(ta, "<b title='</textarea><img src=x onerror=alert(1)>'>");
    dom.append_html(title, "<!--</TITLE><img src=x onerror=alert(1)>-->");
    let html = dom.to_html();
    assert_eq!(
        html,
        r#"<textarea><b title="<\/textarea><img src=x onerror=alert(1)>"></b></textarea><title><!--<\/TITLE><img src=x onerror=alert(1)>--></title>"#
    );
    assert_eq!(reparsed_tags(&html), ["textarea", "title"]);

    // Nested: only the outermost element's end tag can end the text.
    let mut dom = parse("<style></style>");
    let st = dom.root().unwrap().id();
    let inner = dom.create_element("script").unwrap();
    dom.set_text(inner, "</script></style><img src=x onerror=alert(1)>");
    dom.append_child(st, inner);
    assert_eq!(
        dom.to_html(),
        "<style><script></script><\\/style><img src=x onerror=alert(1)></script></style>"
    );
    assert_eq!(reparsed_tags(&dom.to_html()), ["style"]);
}

// --- rename --------------------------------------------------------------

#[test]
fn rename_elements_only() {
    let mut dom = parse("<B id=x>bold</B>text");
    let b = dom.root().unwrap().id();
    dom.rename(b, "Strong");
    assert_eq!(dom.root().unwrap().tag_name(), Some("strong"));
    let text = dom.roots().nth(1).unwrap().id();
    dom.rename(text, "div");
    assert_eq!(dom.to_html(), r#"<strong id="x">bold</strong>text"#);
    assert_eq!(dom.find_by_tag("strong").count(), 1);
    assert_eq!(dom.find_by_tag("b").count(), 0);
}

// --- name validation -----------------------------------------------------

/// Names that would break out of a tag if written as they are.
const BAD_NAMES: [&str; 13] = [
    "",
    "x y",
    "x\ty",
    "x\ny",
    "a\"b",
    "a'b",
    "a<b",
    "a>b",
    "a/b",
    "a=b",
    "a\0b",
    "x><script>alert(1)</script><i y",
    "b><img src=x onerror=alert(1)",
];

#[test]
fn set_attr_refuses_invalid_names() {
    let mut dom = parse("<p>hi</p>");
    let p = dom.root().unwrap().id();
    for name in BAD_NAMES {
        dom.set_attr(p, name, "v");
        assert_eq!(dom.to_html(), "<p>hi</p>", "{name:?}");
    }
    // Everything else is fine, digits and non-ASCII included.
    for name in ["data-x", "x:y", "_a.b", "1x", "@click", "data-é"] {
        dom.set_attr(p, name, "v");
        assert_eq!(dom.root().unwrap().attr(name), Some("v"), "{name:?}");
    }
    assert_eq!(
        dom.to_html(),
        r#"<p data-x="v" x:y="v" _a.b="v" 1x="v" @click="v" data-é="v">hi</p>"#
    );
    // remove_attr needs no validation: no name it is given gets written.
    dom.remove_attr(p, "");
    dom.remove_attr(p, "a b");
    assert_eq!(dom.root().unwrap().attributes().count(), 6);
}

#[test]
fn rename_refuses_invalid_names() {
    let mut dom = parse("<p class=x>hi</p>");
    let p = dom.root().unwrap().id();
    let tag_only = ["1x", "-x", "_x", ":x", "!--", "?x", "éx"];
    for name in BAD_NAMES.iter().chain(&tag_only) {
        dom.rename(p, name);
        assert_eq!(dom.to_html(), r#"<p class="x">hi</p>"#, "{name:?}");
    }
    for name in ["H1", "my-élément", "svg:rect", "x1"] {
        dom.rename(p, name);
        assert_eq!(
            dom.root().unwrap().tag_name(),
            Some(name.to_ascii_lowercase().as_str())
        );
    }
}

#[test]
fn a_name_that_is_not_a_tag_cannot_expose_attribute_values() {
    // After `<`, only an ASCII letter starts a tag: `<1x title="...">` would
    // be text, and the attribute value parsed as markup.
    let mut dom = parse("<p>hi</p>");
    let p = dom.root().unwrap().id();
    dom.set_attr(p, "title", "--><img src=x onerror=alert(1)>");
    for name in ["1x", "!--", "?x"] {
        dom.rename(p, name);
    }
    let html = dom.to_html();
    assert_eq!(reparsed_tags(&html), ["p"]);
}

#[test]
fn create_element_and_wrap_refuse_invalid_names() {
    let mut dom = parse("<p>hi</p>");
    let text = dom.root().unwrap().first_child().unwrap().id();
    let len = dom.len();
    for name in BAD_NAMES.iter().chain(&["1x", "!x"]) {
        assert!(dom.create_element(name).is_none(), "{name:?}");
        assert!(dom.wrap(text, name).is_none(), "{name:?}");
    }
    assert_eq!(dom.len(), len, "nothing was allocated");
    assert_eq!(dom.to_html(), "<p>hi</p>");
    assert_consistent(&dom, &[]);

    let em = dom.wrap(text, "EM").unwrap();
    assert_eq!(dom.get(em).unwrap().tag_name(), Some("em"));
    assert_eq!(dom.to_html(), "<p><em>hi</em></p>");
}

// --- parsed fragments ----------------------------------------------------

#[test]
fn append_html_cost_does_not_grow_with_the_parents_depth() {
    // One cycle check per fragment root would climb all `n` ancestors for
    // each of the `n` roots: ~3.4 s at n = 40k in release, ~20 s in debug.
    let n = 40_000;
    let mut dom = parse(&"<div>".repeat(n));
    let deepest = dom.nodes().last().unwrap().id();
    let frag = "<i></i>".repeat(n);
    let start = std::time::Instant::now();
    let ids = dom.append_html(deepest, &frag);
    assert!(start.elapsed().as_secs() < 2, "took {:?}", start.elapsed());
    assert_eq!(ids.len(), n);
    assert_eq!(dom.get(deepest).unwrap().children().count(), n);
    assert_eq!(dom.find_by_tag("i").count(), n);
    assert!(ids.iter().all(|&id| !dom.get(id).unwrap().is_detached()));

    // Into a detached parent: linked, but left detached.
    let card = dom.create_element("section").unwrap();
    let ids = dom.append_html(card, "<i>a</i>b");
    assert!(ids.iter().all(|&id| dom.get(id).unwrap().is_detached()));
    assert_eq!(
        dom.get(card).unwrap().to_html(),
        "<section><i>a</i>b</section>"
    );
}

#[test]
fn fragment_insertion_in_all_four_positions() {
    let mut dom = parse("<ul><li>c</li></ul>");
    let ul = dom.root().unwrap().id();
    let c = tag_ids(&dom, "li")[0];

    let ids = dom.append_html(ul, "<li>e<li>f");
    assert_eq!(ids.len(), 2);
    let ids = dom.prepend_html(ul, "<li>a</li><li>b</li>");
    assert_eq!(ids.len(), 2);
    let ids = dom.insert_html_after(c, "<li>d</li>");
    assert_eq!(ids.len(), 1);
    let ids = dom.insert_html_before(c, "<!--before c-->");
    assert_eq!(dom.get(ids[0]).unwrap().comment(), Some("before c"));

    assert_eq!(
        dom.to_html(),
        "<ul><li>a</li><li>b</li><!--before c--><li>c</li><li>d</li><li>e</li><li>f</li></ul>"
    );
    assert_eq!(texts(&dom), ["a", "b", "c", "d", "e", "f"]);
    let items: Vec<_> = dom.find_by_tag("li").map(|n| n.text_content()).collect();
    assert_eq!(items, ["a", "b", "c", "d", "e", "f"]);
    assert_consistent(&dom, &[]);
}

#[test]
fn fragment_insertion_returns_top_level_ids_in_order() {
    let mut dom = parse("<div></div>");
    let div = dom.root().unwrap().id();
    let ids = dom.append_html(div, "one<b>two</b><!--three-->four");
    let kinds: Vec<_> = ids
        .iter()
        .map(|&id| dom.get(id).unwrap().outer_html())
        .collect();
    assert_eq!(kinds, ["one", "<b>two</b>", "<!--three-->", "four"]);
    assert!(dom.append_html(div, "").is_empty());
    assert_consistent(&dom, &[]);
}

#[test]
fn fragment_strings_are_reinterned_and_entities_decoded() {
    let mut dom = parse("<p>x</p>");
    let p = dom.root().unwrap().id();
    dom.append_html(
        p,
        r#" <a href="/q?a=1&amp;b=2" TITLE='T&eacute;'>Tom &amp; Jerry</a>"#,
    );
    let a = dom.find_by_tag("a").next().unwrap();
    assert_eq!(a.attr("href"), Some("/q?a=1&b=2"));
    assert_eq!(a.attr("title"), Some("Té"));
    assert_eq!(a.text_content(), "Tom & Jerry");
    assert_eq!(
        dom.to_html(),
        r#"<p>x <a href="/q?a=1&amp;b=2" title="Té">Tom &amp; Jerry</a></p>"#
    );
}

#[test]
fn fragment_parse_errors_are_not_added_and_nodes_have_no_source() {
    let src = "<p>x</p>";
    let mut dom = parse(src);
    assert!(dom.errors().is_empty());
    let p = dom.root().unwrap().id();
    let ids = dom.append_html(p, "<b><i>mis</b>nested</i> &bogus; </stray>");
    assert!(
        dom.errors().is_empty(),
        "fragment errors leak: {:?}",
        dom.errors()
    );
    for &id in &ids {
        let n = dom.get(id).unwrap();
        assert!(n.source_range().is_none());
        assert!(n.descendants().all(|d| d.source_range().is_none()));
    }
    // Original nodes keep theirs.
    assert_eq!(dom.root().unwrap().source_range(), Some(0..src.len()));
}

#[test]
fn fragment_insertion_refuses_impossible_targets() {
    let mut dom = parse("<p>text<br></p>");
    let text = dom.root().unwrap().first_child().unwrap().id();
    let br = tag_ids(&dom, "br")[0];
    let before = dom.len();
    assert!(dom.append_html(text, "<b>x</b>").is_empty());
    assert!(dom.prepend_html(br, "<b>x</b>").is_empty());
    // A detached node with no parent has no siblings to insert next to.
    let orphan = dom.create_element("div").unwrap();
    assert!(dom.insert_html_before(orphan, "<b>x</b>").is_empty());
    assert!(dom.insert_html_after(orphan, "<b>x</b>").is_empty());
    assert_eq!(dom.len(), before + 1); // only the orphan was allocated
    assert_eq!(dom.to_html(), "<p>text<br></p>");
}

#[test]
fn fragment_insertion_at_the_top_level() {
    let mut dom = parse("<p>b</p>");
    let p = dom.root().unwrap().id();
    dom.insert_html_before(p, "<!doctype html><p>a</p>");
    dom.insert_html_after(p, "<p>c</p>tail");
    assert_eq!(dom.to_html(), "<!doctype html><p>a</p><p>b</p><p>c</p>tail");
    assert_eq!(dom.roots().count(), 5);
    assert_eq!(dom.root().unwrap().to_html(), "<!doctype html>");
    assert_eq!(texts(&dom), ["a", "b", "c", "tail"]);
    #[cfg(feature = "query")]
    assert_eq!(dom.select("p + p").count(), 2);
    assert_consistent(&dom, &[]);
}

#[test]
fn fragment_into_a_detached_subtree_stays_detached() {
    let mut dom = parse("<main></main>");
    let main = dom.root().unwrap().id();
    let card = dom.create_element("section").unwrap();
    let ids = dom.append_html(card, "<h2>Title</h2><p>Body</p>");
    assert!(ids.iter().all(|&id| dom.get(id).unwrap().is_detached()));
    assert_eq!(dom.nodes().count(), 1);
    assert!(dom.find_by_tag("h2").next().is_none());
    assert_consistent(&dom, &[card]);

    assert!(dom.append_child(main, card));
    assert_eq!(dom.find_by_tag("h2").count(), 1);
    assert_eq!(
        dom.to_html(),
        "<main><section><h2>Title</h2><p>Body</p></section></main>"
    );
    assert_consistent(&dom, &[]);
}

// --- create / append_child / insert_before -------------------------------

#[test]
fn created_nodes_are_detached_until_attached() {
    let mut dom = parse("<p>a</p>");
    let before = dom.nodes().count();
    let em = dom.create_element("EM").unwrap();
    let t = dom.create_text("hi");
    assert!(dom.get(em).unwrap().is_detached());
    assert_eq!(dom.get(em).unwrap().tag_name(), Some("em"));
    assert!(dom.get(em).unwrap().source_range().is_none());
    assert_eq!(dom.nodes().count(), before);
    assert_eq!(dom.find_by_tag("em").count(), 0);

    assert!(dom.append_child(em, t)); // detached into detached
    assert!(dom.get(t).unwrap().is_detached());
    assert_eq!(dom.get(em).unwrap().to_html(), "<em>hi</em>");

    let p = dom.root().unwrap().id();
    assert!(dom.append_child(p, em));
    assert!(!dom.get(t).unwrap().is_detached());
    assert_eq!(dom.to_html(), "<p>a<em>hi</em></p>");
    assert_consistent(&dom, &[]);
}

#[test]
fn moving_nodes_around_keeps_document_order() {
    let mut dom = parse("<ol><li>1</li><li>2</li><li>3</li></ol><ul><li>4</li></ul>");
    let li = tag_ids(&dom, "li");
    let ul = tag_ids(&dom, "ul")[0];

    // Move the first item to the end of the other list.
    assert!(dom.append_child(ul, li[0]));
    assert_eq!(texts(&dom), ["2", "3", "4", "1"]);
    // ...and the last one back to the front of the first list.
    assert!(dom.insert_before(li[1], li[0]));
    assert_eq!(texts(&dom), ["1", "2", "3", "4"]);
    // Swap two siblings.
    assert!(dom.insert_before(li[1], li[2]));
    assert_eq!(texts(&dom), ["1", "3", "2", "4"]);
    // A whole list before the other, at the top level.
    let ol = tag_ids(&dom, "ol")[0];
    assert!(dom.insert_before(ol, ul));
    assert_eq!(texts(&dom), ["4", "1", "3", "2"]);
    assert_eq!(dom.root().unwrap().id(), ul);
    assert_eq!(
        dom.to_html(),
        "<ul><li>4</li></ul><ol><li>1</li><li>3</li><li>2</li></ol>"
    );
    #[cfg(feature = "query")]
    {
        let order: Vec<_> = dom.select("li").map(|n| n.text_content()).collect();
        assert_eq!(order, ["4", "1", "3", "2"]);
        assert_eq!(dom.select_first("li").unwrap().text_content(), "4");
        assert_eq!(dom.select("ul + ol > li:first-child").count(), 1);
    }
    let found: Vec<_> = dom.find_by_tag("li").map(|n| n.text_content()).collect();
    assert_eq!(found, ["4", "1", "3", "2"]);
    assert_consistent(&dom, &[]);
}

#[test]
fn moves_into_own_subtree_are_refused() {
    let mut dom = parse("<div id=a><div id=b><p id=c>x</p></div></div>");
    let a = dom.find_by_id("a").unwrap().id();
    let b = dom.find_by_id("b").unwrap().id();
    let c = dom.find_by_id("c").unwrap().id();
    let html = dom.to_html();

    assert!(!dom.append_child(a, a));
    assert!(!dom.append_child(b, a));
    assert!(!dom.append_child(c, a));
    assert!(!dom.insert_before(c, a));
    assert!(!dom.insert_before(b, b));
    assert!(dom.wrap(a, "section").is_some()); // wrapping is fine
    let section = dom.root().unwrap().id();
    assert!(!dom.append_child(c, section));
    assert_eq!(dom.to_html(), format!("<section>{html}</section>"));
    assert_consistent(&dom, &[]);
}

#[test]
fn append_child_refuses_non_containers() {
    let mut dom = parse("<p>t<img><!--c--></p>");
    let p = dom.root().unwrap().id();
    let kids: Vec<_> = dom.root().unwrap().children().map(|n| n.id()).collect();
    let x = dom.create_element("x").unwrap();
    for &k in &kids {
        assert!(!dom.append_child(k, x));
    }
    assert!(dom.get(x).unwrap().is_detached());
    assert!(dom.append_child(p, x));
    assert_eq!(dom.to_html(), "<p>t<img><!--c--><x></x></p>");
}

#[test]
fn insert_before_a_detached_orphan_is_refused() {
    let mut dom = parse("<p>a</p>");
    let p = dom.root().unwrap().id();
    let orphan = dom.create_element("div").unwrap();
    assert!(!dom.insert_before(orphan, p));
    dom.remove(p);
    let q = dom.create_element("q").unwrap();
    assert!(!dom.insert_before(p, q)); // removed root: no longer top-level
    assert_eq!(dom.roots().count(), 0);
}

#[test]
fn removed_subtrees_can_be_reattached() {
    let mut dom = parse("<div><p>a <b>b</b></p></div><footer></footer>");
    let p = tag_ids(&dom, "p")[0];
    let b = tag_ids(&dom, "b")[0];
    dom.remove(p);
    assert!(dom.get(b).unwrap().is_detached());
    let footer = tag_ids(&dom, "footer")[0];
    assert!(dom.append_child(footer, p));
    assert!(!dom.get(b).unwrap().is_detached());
    assert_eq!(
        dom.to_html(),
        "<div></div><footer><p>a <b>b</b></p></footer>"
    );
    // Removing a node inside a removed subtree only unlinks it.
    dom.remove(footer);
    dom.remove(b);
    assert_eq!(
        dom.get(footer).unwrap().to_html(),
        "<footer><p>a </p></footer>"
    );
    assert_consistent(&dom, &[footer, b]);
}

// --- insert_after / prepend_child / append_root / replace_with -----------

#[test]
fn insert_after_in_the_middle_at_the_end_and_at_the_top_level() {
    let mut dom = parse("<ol><li>1</li><li>3</li></ol><p>x</p>");
    let li = tag_ids(&dom, "li");
    let two = dom.create_element("li").unwrap();
    let t = dom.create_text("2");
    dom.append_child(two, t);
    assert!(dom.insert_after(li[0], two));
    assert_eq!(texts(&dom), ["1", "2", "3", "x"]);
    // After the last child: the parent's last_child follows.
    assert!(dom.insert_after(li[1], li[0]));
    assert_eq!(texts(&dom), ["2", "3", "1", "x"]);
    let ol = tag_ids(&dom, "ol")[0];
    assert_eq!(dom.get(ol).unwrap().last_child().unwrap().id(), li[0]);
    // After the last top-level node, and between two.
    let p = tag_ids(&dom, "p")[0];
    assert!(dom.insert_after(p, li[1]));
    assert_eq!(
        dom.to_html(),
        "<ol><li>2</li><li>1</li></ol><p>x</p><li>3</li>"
    );
    assert!(dom.insert_after(ol, li[1]));
    assert_eq!(
        dom.to_html(),
        "<ol><li>2</li><li>1</li></ol><li>3</li><p>x</p>"
    );
    assert_eq!(dom.roots().count(), 3);
    assert_consistent(&dom, &[]);
}

#[test]
fn insert_after_its_own_next_sibling_or_itself() {
    let mut dom = parse("<p>a</p><p>b</p><p>c</p>");
    let p = tag_ids(&dom, "p");
    // Already right after the reference: stays, and that is a success.
    assert!(dom.insert_after(p[0], p[1]));
    assert_eq!(dom.to_html(), "<p>a</p><p>b</p><p>c</p>");
    assert!(dom.insert_after(p[1], p[2]));
    assert_eq!(dom.to_html(), "<p>a</p><p>b</p><p>c</p>");
    // Swapping neighbours both ways.
    assert!(dom.insert_after(p[1], p[0]));
    assert_eq!(dom.to_html(), "<p>b</p><p>a</p><p>c</p>");
    assert!(dom.insert_after(p[2], p[0]));
    assert_eq!(dom.to_html(), "<p>b</p><p>c</p><p>a</p>");
    // Itself: refused.
    assert!(!dom.insert_after(p[2], p[2]));
    assert_eq!(dom.to_html(), "<p>b</p><p>c</p><p>a</p>");
    assert_consistent(&dom, &[]);
}

#[test]
fn insert_after_refuses_cycles_and_orphans() {
    let mut dom = parse("<div id=a><div id=b><p id=c>x</p></div></div>");
    let a = dom.find_by_id("a").unwrap().id();
    let b = dom.find_by_id("b").unwrap().id();
    let c = dom.find_by_id("c").unwrap().id();
    let html = dom.to_html();
    assert!(!dom.insert_after(c, a));
    assert!(!dom.insert_after(c, b));
    assert!(!dom.insert_after(b, a));
    let orphan = dom.create_element("i").unwrap();
    assert!(!dom.insert_after(orphan, c));
    assert!(!dom.insert_after(a, unknown_id(&dom)));
    assert_eq!(dom.to_html(), html);
    // A removed top-level node is no longer a place to insert at.
    dom.remove(a);
    assert!(!dom.insert_after(a, orphan));
    assert!(dom.get(orphan).unwrap().is_detached());
    assert_consistent(&dom, &[a, orphan]);
}

#[test]
fn insert_after_into_and_out_of_removed_subtrees() {
    let mut dom = parse("<main><p>a</p></main><aside><b>b</b><i>i</i></aside>");
    let aside = tag_ids(&dom, "aside")[0];
    let b = tag_ids(&dom, "b")[0];
    let i = tag_ids(&dom, "i")[0];
    let p = tag_ids(&dom, "p")[0];
    dom.remove(aside);
    // Next to a node in a removed subtree: the moved node is detached too.
    assert!(dom.insert_after(b, p));
    assert!(dom.get(p).unwrap().is_detached());
    assert_eq!(
        dom.get(aside).unwrap().to_html(),
        "<aside><b>b</b><p>a</p><i>i</i></aside>"
    );
    assert_eq!(dom.to_html(), "<main></main>");
    // And back out of it, attached again with its subtree.
    let main = tag_ids(&dom, "main")[0];
    assert!(dom.insert_after(main, i));
    assert!(!dom.get(i).unwrap().is_detached());
    assert_eq!(dom.to_html(), "<main></main><i>i</i>");
    assert_consistent(&dom, &[aside]);
}

#[test]
fn prepend_child_puts_nodes_first() {
    let mut dom = parse("<ul><li>b</li></ul><div></div><p>t<br></p>");
    let ul = tag_ids(&dom, "ul")[0];
    let div = tag_ids(&dom, "div")[0];
    let li = tag_ids(&dom, "li")[0];
    let a = dom.create_element("li").unwrap();
    let t = dom.create_text("a");
    assert!(dom.prepend_child(a, t)); // into an empty, detached element
    assert!(dom.get(t).unwrap().is_detached());
    assert!(dom.prepend_child(ul, a));
    assert!(!dom.get(t).unwrap().is_detached());
    assert_eq!(
        dom.to_html(),
        "<ul><li>a</li><li>b</li></ul><div></div><p>t<br></p>"
    );
    // Already first: stays, and that is a success.
    assert!(dom.prepend_child(ul, a));
    assert_eq!(dom.get(ul).unwrap().first_child().unwrap().id(), a);
    // Into an empty element: first and last child at once.
    assert!(dom.prepend_child(div, li));
    let d = dom.get(div).unwrap();
    assert_eq!(d.first_child().map(|n| n.id()), Some(li));
    assert_eq!(d.last_child().map(|n| n.id()), Some(li));
    // A top-level node into an element.
    assert!(dom.prepend_child(div, ul));
    assert_eq!(
        dom.to_html(),
        "<div><ul><li>a</li></ul><li>b</li></div><p>t<br></p>"
    );
    assert_eq!(texts(&dom), ["a", "b", "t"]);
    assert_consistent(&dom, &[]);
}

#[test]
fn prepend_child_refuses_non_containers_and_cycles() {
    let mut dom = parse("<div id=a><p id=b>t<br><!--c--></p></div>");
    let a = dom.find_by_id("a").unwrap().id();
    let b = dom.find_by_id("b").unwrap().id();
    let html = dom.to_html();
    let x = dom.create_element("x").unwrap();
    let kids: Vec<_> = dom.get(b).unwrap().children().map(|n| n.id()).collect();
    for &k in &kids {
        assert!(!dom.prepend_child(k, x)); // text, <br>, comment
    }
    assert!(!dom.prepend_child(a, a));
    assert!(!dom.prepend_child(b, a));
    assert!(dom.get(x).unwrap().is_detached());
    assert_eq!(dom.to_html(), html);
    assert_consistent(&dom, &[x]);
}

#[test]
fn append_root_moves_nodes_to_the_end_of_the_top_level() {
    let mut dom = parse("<!doctype html><main><nav>n</nav><p>x</p></main><footer>f</footer>");
    let nav = tag_ids(&dom, "nav")[0];
    let footer = tag_ids(&dom, "footer")[0];
    assert!(dom.append_root(nav));
    assert_eq!(
        dom.to_html(),
        "<!doctype html><main><p>x</p></main><footer>f</footer><nav>n</nav>"
    );
    // Already last: stays.
    assert!(dom.append_root(nav));
    assert_eq!(dom.roots().last().unwrap().id(), nav);
    // A top-level node from the front.
    let doctype = dom.root().unwrap().id();
    assert!(dom.append_root(doctype));
    assert_eq!(dom.root().unwrap().tag_name(), Some("main"));
    assert_eq!(dom.roots().last().unwrap().id(), doctype);
    // A removed node, subtree and all, comes back.
    dom.remove(footer);
    assert!(dom.append_root(footer));
    assert!(
        !dom.get(dom.get(footer).unwrap().first_child().unwrap().id())
            .unwrap()
            .is_detached()
    );
    assert_eq!(
        dom.to_html(),
        "<main><p>x</p></main><nav>n</nav><!doctype html><footer>f</footer>"
    );
    #[cfg(feature = "query")]
    assert_eq!(dom.select("main ~ footer").count(), 1);
    assert!(!dom.append_root(unknown_id(&dom)));
    assert_consistent(&dom, &[]);
}

#[test]
fn append_root_fills_an_emptied_document() {
    let mut dom = parse("<p>a</p>");
    let p = dom.root().unwrap().id();
    dom.remove(p);
    assert_eq!(dom.roots().count(), 0);
    let t = dom.create_text("text");
    assert!(dom.append_root(t));
    assert!(dom.append_root(p));
    assert_eq!(dom.root().unwrap().id(), t);
    assert_eq!(dom.to_html(), "text<p>a</p>");
    assert_eq!(texts(&dom), ["text", "a"]);
    assert_consistent(&dom, &[]);
}

#[test]
fn replace_with_created_moved_and_inner_nodes() {
    let mut dom = parse("<p>a <span>b</span> c</p><hr><div class=w><em>keep</em></div>");
    let span = tag_ids(&dom, "span")[0];
    let b = dom.create_element("b").unwrap();
    let t = dom.create_text("B");
    dom.append_child(b, t);
    assert!(dom.replace_with(span, b));
    assert_eq!(
        dom.to_html(),
        "<p>a <b>B</b> c</p><hr><div class=\"w\"><em>keep</em></div>"
    );
    assert!(dom.get(span).unwrap().is_detached());
    assert_eq!(dom.get(span).unwrap().to_html(), "<span>b</span>");

    // A wrapper replaced by its own child.
    let w = dom.find_by_class("w").next().unwrap().id();
    let em = tag_ids(&dom, "em")[0];
    assert!(dom.replace_with(w, em));
    assert_eq!(dom.to_html(), "<p>a <b>B</b> c</p><hr><em>keep</em>");
    assert_eq!(dom.get(w).unwrap().children().count(), 0);

    // By a sibling: the sibling moves into its place.
    let hr = tag_ids(&dom, "hr")[0];
    let p = tag_ids(&dom, "p")[0];
    assert!(dom.replace_with(p, em));
    assert_eq!(dom.to_html(), "<em>keep</em><hr>");
    assert_eq!(dom.root().unwrap().id(), em);
    assert_eq!(dom.roots().last().unwrap().id(), hr);

    // The replaced node can go back in.
    assert!(dom.replace_with(hr, p));
    assert_eq!(dom.to_html(), "<em>keep</em><p>a <b>B</b> c</p>");
    assert_consistent(&dom, &[span, w, hr]);
}

#[test]
fn replace_with_refuses_cycles_itself_and_orphans() {
    let mut dom = parse("<div id=a><div id=b><p id=c>x</p></div></div><hr>");
    let a = dom.find_by_id("a").unwrap().id();
    let b = dom.find_by_id("b").unwrap().id();
    let c = dom.find_by_id("c").unwrap().id();
    let html = dom.to_html();
    assert!(!dom.replace_with(c, a));
    assert!(!dom.replace_with(c, b));
    assert!(!dom.replace_with(b, a));
    assert!(!dom.replace_with(a, a));
    let orphan = dom.create_element("i").unwrap();
    assert!(!dom.replace_with(orphan, c));
    assert!(!dom.replace_with(unknown_id(&dom), c));
    assert!(!dom.replace_with(c, unknown_id(&dom)));
    assert_eq!(dom.to_html(), html);
    assert!(dom.get(orphan).unwrap().is_detached());
    // The other way round is fine: an ancestor replaced by a descendant.
    assert!(dom.replace_with(a, c));
    assert_eq!(dom.to_html(), r#"<p id="c">x</p><hr>"#);
    assert_eq!(
        dom.get(a).unwrap().to_html(),
        r#"<div id="a"><div id="b"></div></div>"#
    );
    assert_consistent(&dom, &[a, orphan]);
}

#[test]
fn replace_with_inside_a_removed_subtree() {
    let mut dom = parse("<main><p>a</p></main><section><b>b</b></section>");
    let section = tag_ids(&dom, "section")[0];
    let b = tag_ids(&dom, "b")[0];
    let p = tag_ids(&dom, "p")[0];
    dom.remove(section);
    assert!(dom.replace_with(b, p));
    assert!(dom.get(p).unwrap().is_detached());
    assert!(dom.get(b).unwrap().is_detached());
    assert_eq!(
        dom.get(section).unwrap().to_html(),
        "<section><p>a</p></section>"
    );
    assert_eq!(dom.to_html(), "<main></main>");
    assert_consistent(&dom, &[section, b]);
}

#[test]
fn moves_on_deep_trees_do_not_recurse() {
    let depth = 100_000;
    let mut dom = parse(&format!("<body></body>{}", "<div>".repeat(depth)));
    let body = dom.root().unwrap().id();
    let divs = tag_ids(&dom, "div");
    let (outer, innermost) = (divs[0], divs[depth - 1]);
    // Every cycle check climbs the whole chain.
    assert!(!dom.insert_after(innermost, outer));
    assert!(!dom.prepend_child(innermost, outer));
    assert!(!dom.replace_with(innermost, outer));
    // Detaching and re-attaching walks it.
    assert!(dom.prepend_child(body, outer));
    assert!(dom.append_root(outer));
    let p = dom.create_element("p").unwrap();
    assert!(dom.replace_with(outer, p));
    assert!(dom.get(innermost).unwrap().is_detached());
    assert_eq!(dom.nodes().count(), 2);
    assert!(dom.insert_after(body, outer));
    assert_eq!(dom.nodes().count(), depth + 2);
    assert!(!dom.get(innermost).unwrap().is_detached());
}

// --- wrap / unwrap -------------------------------------------------------

#[test]
fn wrap_inline_top_level_and_detached() {
    let mut dom = parse("<p>Hello <b>world</b>!</p><hr>");
    let b = tag_ids(&dom, "b")[0];
    let a = dom.wrap(b, "A").unwrap();
    assert_eq!(dom.get(a).unwrap().tag_name(), Some("a"));
    let text = dom.root().unwrap().first_child().unwrap().id();
    let em = dom.wrap(text, "em").unwrap();
    assert_eq!(
        dom.to_html(),
        "<p><em>Hello </em><a><b>world</b></a>!</p><hr>"
    );

    let p = dom.root().unwrap().id();
    let article = dom.wrap(p, "article").unwrap();
    assert_eq!(dom.root().unwrap().id(), article);
    assert_eq!(dom.roots().count(), 2);
    assert_eq!(
        dom.to_html(),
        "<article><p><em>Hello </em><a><b>world</b></a>!</p></article><hr>"
    );

    assert!(dom.wrap(p, "br").is_none()); // void wrapper refused

    let orphan = dom.create_text("loose");
    let span = dom.wrap(orphan, "span").unwrap();
    assert!(dom.get(span).unwrap().is_detached());
    assert_eq!(dom.get(span).unwrap().to_html(), "<span>loose</span>");
    assert_consistent(&dom, &[em, span]);
}

#[test]
fn unwrap_moves_children_into_place() {
    let mut dom = parse("<div><p>a <span>b <i>c</i> d</span> e</p></div>");
    let span = tag_ids(&dom, "span")[0];
    assert!(dom.unwrap(span));
    assert_eq!(dom.to_html(), "<div><p>a b <i>c</i> d e</p></div>");
    assert!(dom.get(span).unwrap().is_detached());
    assert_eq!(dom.get(span).unwrap().children().count(), 0);
    assert_eq!(texts(&dom), ["a ", "b ", "c", " d", " e"]);
    assert!(!dom.unwrap(span)); // removed: nowhere to put children

    // Unwrapping a root promotes its children to the top level.
    let div = dom.root().unwrap().id();
    assert!(dom.unwrap(div));
    assert_eq!(dom.roots().count(), 1);
    assert_eq!(dom.root().unwrap().tag_name(), Some("p"));
    let p = dom.root().unwrap().id();
    assert!(dom.unwrap(p));
    assert_eq!(dom.roots().count(), 5);
    assert_eq!(dom.to_html(), "a b <i>c</i> d e");
    assert_consistent(&dom, &[span, div, p]);

    // Text is not unwrappable.
    let t = dom.root().unwrap().id();
    assert!(!dom.unwrap(t));
}

#[test]
fn unwrap_and_remove_keep_arena_order_fast_path_correct() {
    // Edits that don't reorder keep `nodes()` on the arena scan; it must
    // still agree with the link walk.
    let mut dom = parse("<a><b><c>1</c><d>2</d></b><e>3</e></a><f>4</f>");
    let b = tag_ids(&dom, "b")[0];
    let d = tag_ids(&dom, "d")[0];
    dom.unwrap(b);
    dom.remove(d);
    dom.rename(tag_ids(&dom, "e")[0], "x");
    let t = dom.nodes().find(|n| n.text() == Some("3")).unwrap().id();
    dom.set_text(t, "three");
    assert_eq!(texts(&dom), ["1", "three", "4"]);
    assert_consistent(&dom, &[b, d]);
}

// --- replace_with_html ---------------------------------------------------

#[test]
fn replace_with_html_in_place_and_at_the_top_level() {
    let mut dom = parse("<ul><li>a</li><li class=x>b</li><li>c</li></ul>");
    let x = dom.find_by_class("x").next().unwrap().id();
    let ids = dom.replace_with_html(x, "<li>b1<li>b2");
    assert_eq!(ids.len(), 2);
    assert_eq!(
        dom.to_html(),
        "<ul><li>a</li><li>b1</li><li>b2</li><li>c</li></ul>"
    );
    assert_eq!(texts(&dom), ["a", "b1", "b2", "c"]);
    assert!(dom.get(x).unwrap().is_detached());
    assert_eq!(dom.get(x).unwrap().to_html(), r#"<li class="x">b</li>"#);
    // The returned ids are the inserted top-level nodes, in order.
    let kinds: Vec<_> = ids
        .iter()
        .map(|&id| dom.get(id).unwrap().outer_html())
        .collect();
    assert_eq!(kinds, ["<li>b1</li>", "<li>b2</li>"]);

    // A top-level node: the first and the last.
    let ul = dom.root().unwrap().id();
    let ids = dom.replace_with_html(ul, "<!doctype html>text<p>p</p>");
    assert_eq!(ids.len(), 3);
    assert_eq!(dom.root().unwrap().id(), ids[0]);
    assert_eq!(dom.to_html(), "<!doctype html>text<p>p</p>");
    let p = tag_ids(&dom, "p")[0];
    assert_eq!(dom.replace_with_html(p, "<hr>").len(), 1);
    assert_eq!(dom.to_html(), "<!doctype html>text<hr>");
    assert_eq!(dom.roots().last().unwrap().tag_name(), Some("hr"));
    assert_consistent(&dom, &[x, ul, p]);
}

#[test]
fn replace_with_empty_html_removes_the_node() {
    let mut dom = parse("<p>a <b>b</b> c</p>");
    let b = tag_ids(&dom, "b")[0];
    assert!(dom.replace_with_html(b, "").is_empty());
    assert_eq!(dom.to_html(), "<p>a  c</p>");
    assert!(dom.get(b).unwrap().is_detached());
    assert_consistent(&dom, &[b]);
}

#[test]
fn replace_with_html_refuses_orphans() {
    let mut dom = parse("<p>a</p>");
    let orphan = dom.create_element("div").unwrap();
    let p = dom.root().unwrap().id();
    let len = dom.len();
    assert!(dom.replace_with_html(orphan, "<b>x</b>").is_empty());
    assert!(
        dom.replace_with_html(unknown_id(&dom), "<b>x</b>")
            .is_empty()
    );
    assert_eq!(dom.len(), len, "nothing was parsed in");
    dom.remove(p);
    assert!(dom.replace_with_html(p, "<b>x</b>").is_empty());
    assert_eq!(dom.len(), len);
    assert_eq!(dom.to_html(), "");
    assert_consistent(&dom, &[orphan, p]);
}

#[test]
fn replace_with_html_inside_a_removed_subtree() {
    let mut dom = parse("<main>m</main><aside><p>old</p><i>i</i></aside>");
    let aside = tag_ids(&dom, "aside")[0];
    let p = tag_ids(&dom, "p")[0];
    dom.remove(aside);
    let ids = dom.replace_with_html(p, "<p>new</p><b>b</b>");
    assert_eq!(ids.len(), 2);
    assert!(ids.iter().all(|&id| dom.get(id).unwrap().is_detached()));
    assert_eq!(
        dom.get(aside).unwrap().to_html(),
        "<aside><p>new</p><b>b</b><i>i</i></aside>"
    );
    assert_eq!(dom.to_html(), "<main>m</main>");
    assert_eq!(dom.find_by_tag("b").count(), 0);
    // Put back, the new nodes are part of the document.
    let main = tag_ids(&dom, "main")[0];
    assert!(dom.append_child(main, aside));
    assert_eq!(dom.find_by_tag("b").count(), 1);
    assert_consistent(&dom, &[p]);
}

// --- remove_attrs / remove_all_attrs / retain_attrs ----------------------

#[test]
fn remove_attrs_by_name_list() {
    let mut dom = parse(r#"<p ID=a id=b Style="x" class=c data-x=1 onclick=go()>t</p>"#);
    let p = dom.root().unwrap().id();
    // Case-insensitive, duplicates each counted, unknown names ignored.
    assert_eq!(dom.remove_attrs(p, &["id", "STYLE", "missing", ""]), 3);
    assert_eq!(
        dom.to_html(),
        r#"<p class="c" data-x="1" onclick="go()">t</p>"#
    );
    assert_eq!(dom.remove_attrs(p, &[]), 0);
    assert_eq!(dom.remove_attrs(p, &["id"]), 0);
    // Editing goes on as usual afterwards.
    dom.set_attr(p, "title", "t");
    assert_eq!(dom.remove_attrs(p, &["onclick", "data-x"]), 2);
    assert_eq!(dom.to_html(), r#"<p class="c" title="t">t</p>"#);
    assert_eq!(dom.get(p).unwrap().attr("title"), Some("t"));
}

#[test]
fn remove_all_attrs_and_retain_attrs() {
    let mut dom = parse(
        r#"<a href=/x HREF=/y onclick=f() style=s title=t>x</a><img src=i.png alt="" width=1>"#,
    );
    let a = tag_ids(&dom, "a")[0];
    let img = tag_ids(&dom, "img")[0];
    // An allow-list: every `href` stays, in order, whatever its case.
    assert_eq!(dom.retain_attrs(a, &["HREF", "title"]), 2);
    assert_eq!(
        dom.get(a).unwrap().to_html(),
        r#"<a href="/x" href="/y" title="t">x</a>"#
    );
    assert_eq!(dom.retain_attrs(a, &["href", "title"]), 0);
    assert_eq!(dom.retain_attrs(img, &[]), 3); // an empty list keeps nothing
    assert_eq!(dom.remove_all_attrs(a), 3);
    assert_eq!(dom.remove_all_attrs(a), 0);
    assert_eq!(dom.to_html(), "<a>x</a><img>");
    // And attributes can be added again.
    dom.set_attr(img, "src", "j.png");
    dom.set_attr(a, "href", "/z");
    assert_eq!(dom.to_html(), r#"<a href="/z">x</a><img src="j.png">"#);
}

#[test]
fn attribute_list_edits_ignore_non_elements_and_work_when_detached() {
    let mut dom = parse("text<!--c--><div><p class=x id=y>p</p></div>");
    let t = dom.root().unwrap().id();
    let c = dom.roots().nth(1).unwrap().id();
    for id in [t, c] {
        assert_eq!(dom.remove_attrs(id, &["class"]), 0);
        assert_eq!(dom.remove_all_attrs(id), 0);
        assert_eq!(dom.retain_attrs(id, &["id"]), 0);
    }
    // On a removed node and on a created one.
    let div = tag_ids(&dom, "div")[0];
    let p = tag_ids(&dom, "p")[0];
    dom.remove(div);
    assert_eq!(dom.retain_attrs(p, &["id"]), 1);
    assert_eq!(
        dom.get(div).unwrap().to_html(),
        r#"<div><p id="y">p</p></div>"#
    );
    let made = dom.create_element("span").unwrap();
    dom.set_attr(made, "a", "1");
    dom.set_attr(made, "b", "2");
    assert_eq!(dom.remove_attrs(made, &["a"]), 1);
    assert_eq!(dom.get(made).unwrap().to_html(), r#"<span b="2"></span>"#);
    assert_eq!(dom.to_html(), "text<!--c-->");
    assert_consistent(&dom, &[div, made]);
}

// --- by selector: remove_matching / strip_tags ---------------------------

#[cfg(feature = "query")]
#[test]
fn remove_matching_removes_every_match() {
    let mut dom = parse(
        "<div><script>a()</script><p>keep</p><div class=ad>buy <b class=ad>now</b></div></div>\
         <style>s</style>",
    );
    let ad = dom.find_by_class("ad").next().unwrap().id();
    let inner = dom.find_by_class("ad").nth(1).unwrap().id();
    assert_eq!(dom.remove_matching("script, style, .ad"), 4);
    assert_eq!(dom.to_html(), "<div><p>keep</p></div>");
    // The nested match stays inside the removed subtree it went with.
    assert_eq!(
        dom.get(ad).unwrap().to_html(),
        r#"<div class="ad">buy <b class="ad">now</b></div>"#
    );
    assert_eq!(dom.get(inner).unwrap().parent().map(|p| p.id()), Some(ad));
    // Nothing left to match; an invalid selector matches nothing.
    assert_eq!(dom.remove_matching(".ad"), 0);
    assert_eq!(dom.remove_matching("p:hover"), 0);
    let owned = String::from("p");
    let sel = domq::Selector::parse("div").unwrap();
    assert_eq!(dom.remove_matching(&owned), 1);
    assert_eq!(dom.remove_matching(&sel), 1);
    assert_eq!(dom.to_html(), "");
    assert_consistent(&dom, &[ad]);
}

#[cfg(feature = "query")]
#[test]
fn strip_tags_unwraps_every_match() {
    let mut dom = parse(
        "<font>top</font><p>a <span>b <span class=k>c</span></span> \
         <a href=/x>link</a><br></p>",
    );
    assert_eq!(dom.strip_tags("span, font"), 3);
    assert_eq!(
        dom.to_html(),
        r#"top<p>a b c <a href="/x">link</a><br></p>"#
    );
    assert_eq!(texts(&dom), ["top", "a ", "b ", "c", " ", "link"]);
    // Void elements just go.
    assert_eq!(dom.strip_tags("br"), 1);
    // Invalid selectors and missing elements: nothing.
    assert_eq!(dom.strip_tags("a["), 0);
    assert_eq!(dom.strip_tags("table"), 0);
    // Everything: only text is left, at the top level.
    assert_eq!(dom.strip_tags("*"), 2);
    assert_eq!(dom.to_html(), "topa b c link");
    assert!(dom.roots().all(|n| n.is_text()));
    assert_consistent(&dom, &[]);
}

#[cfg(feature = "query")]
#[test]
fn strip_tags_matches_the_document_before_any_unwrapping() {
    // `li + li` matches b and c up front; unwrapping one does not change
    // which others are stripped.
    let mut dom = parse("<ul><li>a</li><li>b</li><li>c</li></ul>");
    assert_eq!(dom.strip_tags("li + li"), 2);
    assert_eq!(dom.to_html(), "<ul><li>a</li>bc</ul>");
    // Removed subtrees are not part of the document: never matched.
    let mut dom = parse("<div><b>x</b></div><b>y</b>");
    let div = tag_ids(&dom, "div")[0];
    dom.remove(div);
    assert_eq!(dom.strip_tags("b"), 1);
    assert_eq!(dom.to_html(), "y");
    assert_eq!(dom.get(div).unwrap().to_html(), "<div><b>x</b></div>");
    assert_consistent(&dom, &[div]);
}

#[cfg(feature = "query")]
#[test]
fn selector_edits_on_deep_trees_do_not_recurse() {
    let depth = 100_000;
    let html = format!("{}x", "<div><span>".repeat(depth / 2));
    let mut dom = parse(&html);
    assert_eq!(dom.strip_tags("span"), depth / 2);
    assert_eq!(dom.find_by_tag("div").count(), depth / 2);
    assert_eq!(dom.remove_matching("div"), depth / 2);
    assert_eq!(dom.nodes().count(), 0);
}

// --- serializers after edits ---------------------------------------------

#[test]
fn serializers_see_the_edited_document() {
    let mut dom =
        parse("<article><h1>Old</h1><p>Keep <b>this</b>.</p><div class=ad>buy</div></article>");
    let h1 = tag_ids(&dom, "h1")[0];
    dom.set_text(h1, "New");
    let ad = dom.find_by_class("ad").next().unwrap().id();
    dom.remove(ad);
    let p = tag_ids(&dom, "p")[0];
    dom.insert_html_after(p, "<ul><li>one<li>two</ul>");
    let b = tag_ids(&dom, "b")[0];
    dom.wrap(b, "em").unwrap();
    dom.unwrap(b);

    assert_eq!(
        dom.to_html(),
        "<article><h1>New</h1><p>Keep <em>this</em>.</p><ul><li>one</li><li>two</li></ul></article>"
    );
    assert_eq!(dom.to_text(), "New\n\nKeep this.\n\none\ntwo");
    #[cfg(feature = "markdown")]
    assert_eq!(dom.to_markdown(), "# New\n\nKeep *this*.\n\n- one\n- two");
    #[cfg(feature = "json")]
    {
        let json = dom.to_json();
        assert!(json.contains(r#""tag":"em""#));
        assert!(!json.contains("buy"));
        assert!(!json.contains(r#""tag":"b""#));
    }
    // Round-trips through the parser.
    assert_eq!(parse(&dom.to_html()).to_html(), dom.to_html());
    assert_consistent(&dom, &[ad, b]);
}

#[test]
fn editing_deep_trees_does_not_recurse() {
    let depth = 50_000;
    let mut html = String::from("<body></body>");
    html.push_str(&"<div>".repeat(depth));
    let mut dom = parse(&html);
    let body = dom.root().unwrap().id();
    let divs = tag_ids(&dom, "div");
    let (outer, innermost) = (divs[0], divs[depth - 1]);

    // Every step walks or climbs a 50k-deep chain; all of it is iterative.
    let main = dom.wrap(outer, "main").unwrap();
    assert!(!dom.append_child(innermost, main)); // the cycle check climbs it
    dom.remove(main); // flags the chain detached
    assert!(dom.get(innermost).unwrap().is_detached());
    assert_eq!(dom.nodes().count(), 1);
    assert_eq!(dom.append_html(innermost, "<span>x</span>").len(), 1);
    assert!(dom.append_child(body, main)); // and attached again
    assert_eq!(dom.find_by_tag("span").count(), 1);
    assert_eq!(dom.nodes().count(), depth + 4); // body, main, divs, span, "x"
    assert!(dom.to_html().len() > depth);
    dom.set_text(outer, "flat"); // detaches a 50k-deep subtree
    assert_eq!(dom.to_html(), "<body><main><div>flat</div></main></body>");
}

/// Creating `<noscript>` elements (and parsing fragments that hold them) must
/// not re-walk the document each time: the answer to "does `<noscript>` hold
/// the page's content?" is worked out when a reader asks. The ceiling is the
/// convention of `LINEAR_TIME_LIMIT_MS` in `tests/parsing.rs`; the walk per
/// edit took tens of seconds in a debug build.
#[test]
fn creating_many_noscript_elements_is_linear() {
    use std::time::{Duration, Instant};

    let html = "<p>Some text of the page, a sentence or so.</p>".repeat(30_000);
    let mut dom = parse(&format!("<div>{html}</div>"));
    let body = dom.root().unwrap().id();
    let start = Instant::now();
    for _ in 0..1_000 {
        let n = dom.create_element("noscript").unwrap();
        dom.append_child(body, n);
        dom.append_html(body, "<noscript>x</noscript>");
    }
    let edits = start.elapsed();
    let text = dom.to_text();
    assert!(!text.is_empty());
    let total = start.elapsed();
    assert!(edits < Duration::from_secs(5), "edits took {edits:?}");
    assert!(
        total < Duration::from_secs(5),
        "edits and read took {total:?}"
    );
    // The answer follows the edits: the noscript text is outside the page's.
    assert!(text.ends_with("or so."), "{:?}", &text[text.len() - 20..]);
}
