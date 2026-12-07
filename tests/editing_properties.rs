//! Property tests for the editing API: random sequences of edits on random
//! documents never panic, never create cycles, and always leave a tree whose
//! links, detached flags and document order agree with each other — and
//! whose HTML never re-parses into markup that no edit created.

use std::collections::HashSet;

use domq::{Dom, NodeId, parse};
use proptest::prelude::*;

/// Small HTML built from structural pieces, so documents have real nesting,
/// implicit closes, void elements and stray end tags. `<inj>` appears only
/// inside comments and attribute values: never as an element.
fn html() -> impl Strategy<Value = String> {
    let pieces = vec![
        "<div>",
        "</div>",
        "<p>",
        "</p>",
        "<li>",
        "<ul>",
        "</ul>",
        "<b>",
        "</b>",
        "<br>",
        "<img>",
        "<!--c-->",
        "text",
        " ",
        "&amp;",
        "<td>",
        "<tr>",
        "<script>x</script>",
        "<style>s</style>",
        "<textarea>t</textarea>",
        "<!--</script><inj>-->",
        "<b title='</style><inj>'>",
        "<i title='</script></textarea><inj>'>",
        "é",
    ];
    proptest::collection::vec(proptest::sample::select(pieces), 0..24).prop_map(|v| v.concat())
}

/// Tag names, valid or not (an invalid one is refused).
fn tag() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        "div", "span", "li", "br", "img", "b", "script", "textarea", "P", "", "b><inj", "1x", "x y",
    ])
}

/// What `rename`, `create_element` and `wrap` accept.
fn valid_tag_name(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_alphabetic()) && valid_attr_name(t)
}

/// What `set_attr` accepts.
fn valid_attr_name(k: &str) -> bool {
    !k.is_empty()
        && !k
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b"\"'<>/=\0".contains(&b))
}

/// Text for `set_text` / `create_text`: plain, or trying to end a raw-text
/// element early (also split over two text nodes) to inject an `<inj>`.
fn text() -> impl Strategy<Value = String> {
    let payloads = vec![
        "</script><inj>",
        "</STYLE ><inj>",
        "x</textarea/><inj>",
        "x<",
        "/script><inj>",
    ];
    prop_oneof![
        3 => "[a-z<&]{0,4}",
        1 => proptest::sample::select(payloads).prop_map(String::from),
    ]
}

/// Attribute names for `Op::SetAttr`, valid or not.
fn attr_key() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        "data-x", "data-x", "", "x y", "a\"b", "x><inj", "a=b", "a/b", "a\0b",
    ])
}

/// Attribute values for `Op::SetAttr`.
fn attr_value() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec!["1", "<inj>", "\"><inj>", "' <inj", "</script><inj>"])
}

/// Name lists for `remove_attrs` / `retain_attrs`: names the documents of
/// both properties use, in either case, and names they never do.
fn attr_names() -> impl Strategy<Value = Vec<&'static str>> {
    let names = vec![
        "data-x", "DATA-X", "title", "a", "B", "c", "src", "ALT", "class", "id", "", "x y",
    ];
    proptest::collection::vec(proptest::sample::select(names), 0..4)
}

/// Selectors for `strip_tags` / `remove_matching`: plain and structural,
/// matching often or never, and invalid ones (which match nothing).
fn selector() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        "b",
        "div",
        "li",
        "p b",
        "*",
        "li + li",
        ":not(div)",
        "[data-x]",
        "div > *",
        "b, i",
        "script, style",
        "br",
        ":empty",
        "a[",
        "p:hover",
    ])
}

#[derive(Debug, Clone)]
enum Op {
    Remove(usize),
    SetText(usize, String),
    Rename(usize, &'static str),
    SetAttr(usize, &'static str, &'static str),
    AppendHtml(usize, String),
    PrependHtml(usize, String),
    InsertHtmlBefore(usize, String),
    InsertHtmlAfter(usize, String),
    CreateElement(&'static str),
    CreateText(String),
    AppendChild(usize, usize),
    InsertBefore(usize, usize),
    InsertAfter(usize, usize),
    PrependChild(usize, usize),
    AppendRoot(usize),
    ReplaceWith(usize, usize),
    ReplaceWithHtml(usize, String),
    RemoveAttrs(usize, Vec<&'static str>),
    RemoveAllAttrs(usize),
    RetainAttrs(usize, Vec<&'static str>),
    StripTags(&'static str),
    RemoveMatching(&'static str),
    Wrap(usize, &'static str),
    Unwrap(usize),
}

fn op() -> impl Strategy<Value = Op> {
    let i = || any::<usize>();
    prop_oneof![
        i().prop_map(Op::Remove),
        (i(), text()).prop_map(|(a, s)| Op::SetText(a, s)),
        (i(), tag()).prop_map(|(a, t)| Op::Rename(a, t)),
        (i(), attr_key(), attr_value()).prop_map(|(a, k, v)| Op::SetAttr(a, k, v)),
        (i(), html()).prop_map(|(a, h)| Op::AppendHtml(a, h)),
        (i(), html()).prop_map(|(a, h)| Op::PrependHtml(a, h)),
        (i(), html()).prop_map(|(a, h)| Op::InsertHtmlBefore(a, h)),
        (i(), html()).prop_map(|(a, h)| Op::InsertHtmlAfter(a, h)),
        tag().prop_map(Op::CreateElement),
        text().prop_map(Op::CreateText),
        (i(), i()).prop_map(|(a, b)| Op::AppendChild(a, b)),
        (i(), i()).prop_map(|(a, b)| Op::InsertBefore(a, b)),
        (i(), i()).prop_map(|(a, b)| Op::InsertAfter(a, b)),
        (i(), i()).prop_map(|(a, b)| Op::PrependChild(a, b)),
        i().prop_map(Op::AppendRoot),
        (i(), i()).prop_map(|(a, b)| Op::ReplaceWith(a, b)),
        (i(), html()).prop_map(|(a, h)| Op::ReplaceWithHtml(a, h)),
        (i(), attr_names()).prop_map(|(a, n)| Op::RemoveAttrs(a, n)),
        i().prop_map(Op::RemoveAllAttrs),
        (i(), attr_names()).prop_map(|(a, n)| Op::RetainAttrs(a, n)),
        selector().prop_map(Op::StripTags),
        selector().prop_map(Op::RemoveMatching),
        (i(), tag()).prop_map(|(a, t)| Op::Wrap(a, t)),
        i().prop_map(Op::Unwrap),
    ]
}

/// The document by links, bounded so a cycle fails instead of hanging.
fn walk(dom: &Dom) -> Result<Vec<NodeId>, TestCaseError> {
    let limit = dom.len();
    let mut out = Vec::new();
    for r in dom.roots().take(limit + 1) {
        out.push(r.id());
        out.extend(r.descendants().take(limit + 1).map(|d| d.id()));
        prop_assert!(out.len() <= limit, "walk revisits nodes: cycle");
    }
    Ok(out)
}

fn check(dom: &Dom, known: &mut Vec<NodeId>) -> Result<(), TestCaseError> {
    let limit = dom.len();
    let walked = walk(dom)?;
    let in_doc: HashSet<NodeId> = walked.iter().copied().collect();
    prop_assert_eq!(in_doc.len(), walked.len(), "a node appears twice");

    // nodes() — and everything built on it — is exactly the link walk.
    let listed: Vec<_> = dom.nodes().take(limit + 1).map(|n| n.id()).collect();
    prop_assert_eq!(&listed, &walked);
    #[cfg(feature = "query")]
    {
        let selected: Vec<_> = dom.select("*").map(|n| n.id()).collect();
        let elements: Vec<_> = walked
            .iter()
            .copied()
            .filter(|&id| dom.get(id).is_some_and(|n| n.is_element()))
            .collect();
        prop_assert_eq!(selected, elements);
    }

    // Top-level nodes: parentless, attached, linked in order.
    let mut prev = None;
    for r in dom.roots().take(limit + 1) {
        prop_assert!(r.parent().is_none());
        prop_assert!(!r.is_detached());
        prop_assert_eq!(r.prev_sibling().map(|p| p.id()), prev);
        prev = Some(r.id());
    }

    // Every node we know of (attached or not), and its subtree.
    known.extend(walked.iter().copied());
    let mut all: HashSet<NodeId> = HashSet::new();
    for &id in known.iter() {
        let n = dom.get(id).expect("ids stay valid");
        all.insert(id);
        all.extend(n.descendants().take(limit + 1).map(|d| d.id()));
    }
    for &id in &all {
        let n = dom.get(id).expect("ids stay valid");
        prop_assert_eq!(n.is_detached(), !in_doc.contains(&id));
        prop_assert!(
            n.ancestors().take(limit + 1).count() < limit,
            "ancestor cycle"
        );
        let kids: Vec<_> = n.children().take(limit + 1).collect();
        prop_assert!(kids.len() <= limit);
        prop_assert_eq!(
            n.first_child().map(|c| c.id()),
            kids.first().map(|c| c.id())
        );
        prop_assert_eq!(n.last_child().map(|c| c.id()), kids.last().map(|c| c.id()));
        for c in &kids {
            prop_assert_eq!(c.parent().map(|p| p.id()), Some(id));
        }
        if let Some(next) = n.next_sibling() {
            prop_assert_eq!(next.prev_sibling().map(|p| p.id()), Some(id));
        }
        if let Some(prev) = n.prev_sibling() {
            prop_assert_eq!(prev.next_sibling().map(|p| p.id()), Some(id));
        }
        if n.parent().is_none() && n.is_detached() {
            // A detached orphan has no siblings to be linked to.
            prop_assert!(n.prev_sibling().is_none() && n.next_sibling().is_none());
        }
        if !n.is_element() {
            prop_assert!(n.first_child().is_none());
        }
    }
    known.clear();
    known.extend(all);
    known.sort_by_key(|id| id.index());
    Ok(())
}

/// Whether `id` has a place to insert next to: a parent, or the top level.
fn has_place(dom: &Dom, id: NodeId) -> bool {
    dom.get(id)
        .is_some_and(|n| n.parent().is_some() || !n.is_detached())
}

/// Whether `id` is `node` or inside it.
fn within(dom: &Dom, id: NodeId, node: NodeId) -> bool {
    id == node
        || dom
            .get(id)
            .is_some_and(|n| n.ancestors().take(dom.len()).any(|a| a.id() == node))
}

#[cfg(feature = "query")]
fn ids(dom: &Dom) -> Vec<NodeId> {
    dom.nodes().map(|n| n.id()).collect()
}

/// `strip_tags`, checked: every match leaves the document, empty, and every
/// other node keeps its place in document order.
#[cfg(feature = "query")]
fn strip_tags(dom: &mut Dom, selector: &str) {
    let before = ids(dom);
    let matched: HashSet<NodeId> = dom.select(selector).map(|n| n.id()).collect();
    assert_eq!(dom.strip_tags(selector), matched.len());
    for &id in &matched {
        let n = dom.get(id).unwrap();
        assert!(n.is_detached() && n.parent().is_none() && n.first_child().is_none());
    }
    let kept: Vec<_> = before
        .into_iter()
        .filter(|id| !matched.contains(id))
        .collect();
    assert_eq!(ids(dom), kept, "strip_tags({selector:?})");
}

/// `remove_matching`, checked: the matches and their subtrees leave the
/// document, matches inside matches stay where they were, and every other
/// node keeps its place in document order.
#[cfg(feature = "query")]
fn remove_matching(dom: &mut Dom, selector: &str) {
    let before = ids(dom);
    let matched: Vec<(NodeId, Option<NodeId>)> = dom
        .select(selector)
        .map(|n| (n.id(), n.parent().map(|p| p.id())))
        .collect();
    let mut gone: HashSet<NodeId> = HashSet::new();
    for &(id, _) in &matched {
        gone.insert(id);
        gone.extend(dom.get(id).unwrap().descendants().map(|d| d.id()));
    }
    assert_eq!(dom.remove_matching(selector), matched.len());
    for &(id, parent) in &matched {
        let n = dom.get(id).unwrap();
        assert!(n.is_detached());
        match parent {
            Some(p) if gone.contains(&p) => assert_eq!(n.parent().map(|p| p.id()), Some(p)),
            _ => assert!(n.parent().is_none()),
        }
    }
    let kept: Vec<_> = before.into_iter().filter(|id| !gone.contains(id)).collect();
    assert_eq!(ids(dom), kept, "remove_matching({selector:?})");
}

#[cfg(not(feature = "query"))]
fn strip_tags(_: &mut Dom, _: &str) {}
#[cfg(not(feature = "query"))]
fn remove_matching(_: &mut Dom, _: &str) {}

fn apply(dom: &mut Dom, known: &mut Vec<NodeId>, op: &Op) {
    // Targets are picked among every node seen so far, attached or not.
    let at = |i: usize| known[i % known.len()];
    let new: Vec<NodeId> = match *op {
        Op::CreateElement(t) => {
            let id = dom.create_element(t);
            // An invalid name creates nothing.
            assert_eq!(id.is_some(), valid_tag_name(t), "{t:?}");
            id.into_iter().collect()
        }
        Op::CreateText(ref s) => vec![dom.create_text(s)],
        _ if known.is_empty() => vec![],
        Op::Remove(a) => {
            dom.remove(at(a));
            vec![]
        }
        Op::SetText(a, ref s) => {
            dom.set_text(at(a), s);
            vec![]
        }
        Op::Rename(a, t) => {
            let before = dom
                .get(at(a))
                .and_then(|n| n.tag_name())
                .map(str::to_string);
            dom.rename(at(a), t);
            if !valid_tag_name(t) {
                let after = dom.get(at(a)).and_then(|n| n.tag_name());
                assert_eq!(after, before.as_deref(), "renamed to {t:?}");
            }
            vec![]
        }
        Op::SetAttr(a, k, v) => {
            dom.set_attr(at(a), k, v);
            vec![]
        }
        Op::AppendHtml(a, ref h) => dom.append_html(at(a), h),
        Op::PrependHtml(a, ref h) => dom.prepend_html(at(a), h),
        Op::InsertHtmlBefore(a, ref h) => dom.insert_html_before(at(a), h),
        Op::InsertHtmlAfter(a, ref h) => dom.insert_html_after(at(a), h),
        Op::AppendChild(a, b) => {
            dom.append_child(at(a), at(b));
            vec![]
        }
        Op::InsertBefore(a, b) => {
            dom.insert_before(at(a), at(b));
            vec![]
        }
        Op::InsertAfter(a, b) => {
            let (reference, node) = (at(a), at(b));
            let html = dom.to_html();
            let possible =
                node != reference && has_place(dom, reference) && !within(dom, reference, node);
            let next = dom
                .get(reference)
                .and_then(|n| n.next_sibling())
                .map(|n| n.id());
            assert_eq!(dom.insert_after(reference, node), possible);
            if possible {
                let n = dom.get(node).unwrap();
                assert_eq!(n.prev_sibling().map(|p| p.id()), Some(reference));
                let r = dom.get(reference).unwrap();
                assert_eq!(n.parent().map(|p| p.id()), r.parent().map(|p| p.id()));
                assert_eq!(n.is_detached(), r.is_detached());
                // The old next sibling follows, unless it was `node` itself.
                if next != Some(node) {
                    assert_eq!(n.next_sibling().map(|s| s.id()), next);
                }
            } else {
                assert_eq!(dom.to_html(), html);
            }
            vec![]
        }
        Op::PrependChild(a, b) => {
            let (parent, child) = (at(a), at(b));
            let html = dom.to_html();
            if dom.prepend_child(parent, child) {
                let p = dom.get(parent).unwrap();
                assert_eq!(p.first_child().map(|c| c.id()), Some(child));
                assert_eq!(dom.get(child).unwrap().is_detached(), p.is_detached());
            } else {
                assert_eq!(dom.to_html(), html);
                // Only into itself, or into what cannot have children (the
                // void elements `tag()` and `html()` make are <br> and <img>).
                let p = dom.get(parent).unwrap();
                let container = p.tag_name().is_some_and(|t| !matches!(t, "br" | "img"));
                assert!(
                    within(dom, parent, child) || !container,
                    "refused for no reason"
                );
            }
            vec![]
        }
        Op::AppendRoot(a) => {
            let node = at(a);
            assert!(dom.append_root(node));
            assert_eq!(dom.roots().last().map(|r| r.id()), Some(node));
            assert!(!dom.get(node).unwrap().is_detached());
            vec![]
        }
        Op::ReplaceWith(a, b) => {
            let (old, new) = (at(a), at(b));
            let html = dom.to_html();
            let possible = new != old && has_place(dom, old) && !within(dom, old, new);
            let prev_after = |id: NodeId| {
                let p = dom.get(id).unwrap().prev_sibling().map(|s| s.id());
                if p == Some(new) {
                    dom.get(new).unwrap().prev_sibling().map(|s| s.id())
                } else {
                    p
                }
            };
            let next_after = |id: NodeId| {
                let n = dom.get(id).unwrap().next_sibling().map(|s| s.id());
                if n == Some(new) {
                    dom.get(new).unwrap().next_sibling().map(|s| s.id())
                } else {
                    n
                }
            };
            let o = dom.get(old).unwrap();
            let place = (
                o.parent().map(|p| p.id()),
                o.is_detached(),
                prev_after(old),
                next_after(old),
            );
            assert_eq!(dom.replace_with(old, new), possible);
            if possible {
                let o = dom.get(old).unwrap();
                assert!(o.is_detached() && o.parent().is_none());
                assert!(o.prev_sibling().is_none() && o.next_sibling().is_none());
                let n = dom.get(new).unwrap();
                assert_eq!(n.parent().map(|p| p.id()), place.0);
                assert_eq!(n.is_detached(), place.1);
                assert_eq!(n.prev_sibling().map(|s| s.id()), place.2);
                assert_eq!(n.next_sibling().map(|s| s.id()), place.3);
            } else {
                assert_eq!(dom.to_html(), html);
            }
            vec![]
        }
        Op::ReplaceWithHtml(a, ref h) => {
            let id = at(a);
            let html = dom.to_html();
            let had_place = has_place(dom, id);
            let new = dom.replace_with_html(id, h);
            let n = dom.get(id).unwrap();
            if had_place {
                assert!(n.is_detached() && n.parent().is_none());
            } else {
                assert!(new.is_empty());
                assert_eq!(dom.to_html(), html);
            }
            new
        }
        Op::RemoveAttrs(a, ref names) => {
            let id = at(a);
            let removed = dom.remove_attrs(id, names);
            let n = dom.get(id).unwrap();
            assert!(
                !n.attributes()
                    .any(|(k, _)| names.iter().any(|x| k.eq_ignore_ascii_case(x)))
            );
            assert!(removed == 0 || n.is_element());
            vec![]
        }
        Op::RemoveAllAttrs(a) => {
            let id = at(a);
            let count = dom.get(id).unwrap().attributes().count();
            assert_eq!(dom.remove_all_attrs(id), count);
            assert_eq!(dom.get(id).unwrap().attributes().count(), 0);
            vec![]
        }
        Op::RetainAttrs(a, ref names) => {
            let id = at(a);
            let count = dom.get(id).unwrap().attributes().count();
            let removed = dom.retain_attrs(id, names);
            let n = dom.get(id).unwrap();
            assert!(
                n.attributes()
                    .all(|(k, _)| names.iter().any(|x| k.eq_ignore_ascii_case(x)))
            );
            assert_eq!(n.attributes().count() + removed, count);
            vec![]
        }
        Op::StripTags(sel) => {
            strip_tags(dom, sel);
            vec![]
        }
        Op::RemoveMatching(sel) => {
            remove_matching(dom, sel);
            vec![]
        }
        Op::Wrap(a, t) => {
            let wrapper = dom.wrap(at(a), t);
            assert!(wrapper.is_none() || valid_tag_name(t), "wrapped in {t:?}");
            wrapper.into_iter().collect()
        }
        Op::Unwrap(a) => {
            dom.unwrap(at(a));
            vec![]
        }
    };
    known.extend(new);
}

// --- attribute storage ---------------------------------------------------
//
// Elements share one attribute arena; editing moves an element's run to the
// end of it (and every so often compacts it). Whatever the interleaving of
// attribute edits with everything else, each element must keep exactly the
// attributes a plain per-element list would have.

/// An attribute edit, or any other edit (which must leave attributes alone,
/// except on the nodes it creates).
#[derive(Debug, Clone)]
enum AttrOp {
    Set(usize, String, String),
    Remove(usize, String),
    Other(Op),
}

fn attr_name() -> impl Strategy<Value = String> {
    // Enough distinct names that runs keep growing (and moving), with case
    // variants of the same name — and now and then one `set_attr` refuses.
    let invalid = vec!["", "a b", "a=b", "a\"", "<a", "a>", "a/", "\0"];
    prop_oneof![
        8 => "[a-fA-F]{1,2}",
        1 => proptest::sample::select(invalid).prop_map(String::from),
    ]
}

fn attr_op() -> impl Strategy<Value = AttrOp> {
    let i = || any::<usize>();
    prop_oneof![
        4 => (i(), attr_name(), "[a-z&\"]{0,3}").prop_map(|(a, k, v)| AttrOp::Set(a, k, v)),
        2 => (i(), attr_name()).prop_map(|(a, k)| AttrOp::Remove(a, k)),
        2 => op().prop_map(AttrOp::Other),
    ]
}

/// Documents whose elements already have attributes, duplicates included.
fn html_with_attrs() -> impl Strategy<Value = String> {
    let pieces = vec![
        "<div a=1 b='2'>",
        "<p A=x a=y>",
        "<span c d=\"&amp;\">",
        "</div>",
        "</span>",
        "<img src=i.png alt=\"\">",
        "<b>",
        "text",
        "<li class=x id=y>",
        "<br>",
    ];
    proptest::collection::vec(proptest::sample::select(pieces), 0..16).prop_map(|v| v.concat())
}

type Model = std::collections::HashMap<NodeId, Vec<(String, String)>>;

fn attributes_of(dom: &Dom, id: NodeId) -> Vec<(String, String)> {
    dom.get(id)
        .map(|n| {
            n.attributes()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// Apply an attribute-list edit (`edit`) to the `a`th known node and the same
/// filter (`keep`) to its model; both must remove the same number.
fn model_filter(
    dom: &mut Dom,
    known: &[NodeId],
    model: &mut Model,
    a: usize,
    keep: impl Fn(&str) -> bool,
    edit: impl FnOnce(&mut Dom, NodeId) -> usize,
) -> Result<(), TestCaseError> {
    let Some(&id) = known.get(a % known.len().max(1)) else {
        return Ok(());
    };
    let removed = edit(dom, id);
    let expected = model.get_mut(&id).map_or(0, |attrs| {
        let before = attrs.len();
        attrs.retain(|(k, _)| keep(k));
        before - attrs.len()
    });
    prop_assert_eq!(removed, expected);
    Ok(())
}

/// Start tracking every element we do not know yet, as it is now.
fn track_new(dom: &Dom, known: &[NodeId], model: &mut Model) {
    for &id in known {
        if dom.get(id).is_some_and(|n| n.is_element()) && !model.contains_key(&id) {
            model.insert(id, attributes_of(dom, id));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn attribute_edits_match_a_per_element_model(
        doc in html_with_attrs(),
        ops in proptest::collection::vec(attr_op(), 0..48),
    ) {
        let mut dom = parse(&doc);
        let mut known = Vec::new();
        check(&dom, &mut known)?;
        let mut model = Model::new();
        track_new(&dom, &known, &mut model);
        for op in &ops {
            // `Op::SetAttr` is a `set_attr` too: model it.
            let op = match op {
                AttrOp::Other(Op::SetAttr(a, k, v)) => &AttrOp::Set(*a, k.to_string(), v.to_string()),
                op => op,
            };
            match op {
                AttrOp::Set(a, k, v) => {
                    if let Some(&id) = known.get(a % known.len().max(1)) {
                        dom.set_attr(id, k, v);
                        // An invalid name is refused.
                        if let Some(attrs) = model.get_mut(&id).filter(|_| valid_attr_name(k)) {
                            let k = k.to_ascii_lowercase();
                            // The first attribute with that name is replaced.
                            match attrs.iter_mut().find(|(n, _)| *n == k) {
                                Some(slot) => slot.1 = v.clone(),
                                None => attrs.push((k, v.clone())),
                            }
                        }
                    }
                }
                AttrOp::Remove(a, k) => {
                    if let Some(&id) = known.get(a % known.len().max(1)) {
                        dom.remove_attr(id, k);
                        if let Some(attrs) = model.get_mut(&id) {
                            attrs.retain(|(n, _)| !n.eq_ignore_ascii_case(k));
                        }
                    }
                }
                AttrOp::Other(Op::RemoveAttrs(a, names)) => {
                    let keep = |k: &str| !names.iter().any(|n| k.eq_ignore_ascii_case(n));
                    model_filter(&mut dom, &known, &mut model, *a, keep, |d, id| d.remove_attrs(id, names))?;
                }
                AttrOp::Other(Op::RemoveAllAttrs(a)) => {
                    model_filter(&mut dom, &known, &mut model, *a, |_| false, Dom::remove_all_attrs)?;
                }
                AttrOp::Other(Op::RetainAttrs(a, names)) => {
                    let keep = |k: &str| names.iter().any(|n| k.eq_ignore_ascii_case(n));
                    model_filter(&mut dom, &known, &mut model, *a, keep, |d, id| d.retain_attrs(id, names))?;
                }
                AttrOp::Other(op) => apply(&mut dom, &mut known, op),
            }
            check(&dom, &mut known)?;
            track_new(&dom, &known, &mut model);
            for (&id, attrs) in &model {
                prop_assert_eq!(&attributes_of(&dom, id), attrs, "attributes of {:?}", id);
                let n = dom.get(id).expect("ids stay valid");
                for (k, _) in attrs {
                    // `attr` is the first occurrence.
                    let first = attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
                    prop_assert_eq!(n.attr(k), first);
                    prop_assert!(n.has_attr(k));
                }
            }
        }
        // Attribute values survive serialization (escaped) and re-parsing.
        for (&id, attrs) in &model {
            let html = dom.get(id).expect("ids stay valid").to_html();
            let reparsed = parse(&html);
            let root = reparsed.root().expect("an element serializes to a start tag");
            prop_assert_eq!(&attributes_of(&reparsed, root.id()), attrs, "{}", html);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1024, ..ProptestConfig::default() })]

    #[test]
    fn random_edits_keep_the_tree_consistent(
        doc in html(),
        ops in proptest::collection::vec(op(), 0..24),
    ) {
        let mut dom = parse(&doc);
        let mut known = Vec::new();
        check(&dom, &mut known)?;
        for op in &ops {
            apply(&mut dom, &mut known, op);
            check(&dom, &mut known)?;
        }
        // Serializers never panic on an edited tree, and HTML output is stable
        // through a re-parse of itself.
        let html = dom.to_html();
        let _ = dom.to_text();
        #[cfg(feature = "markdown")]
        let _ = dom.to_markdown();
        #[cfg(feature = "json")]
        let _ = dom.to_json();
        let _ = parse(&html).to_html();

        // No edit makes an `<inj>` element, so none may appear when the HTML
        // is parsed again: names are validated, and nothing inside a raw-text
        // element can end it early.
        let injected = |html: &str| parse(html).find_by_tag("inj").count();
        prop_assert_eq!(injected(&html), 0, "{}", html);
        // Nor in any node's own HTML, or any element's inner HTML put back in
        // its tags. (A node's own HTML inside a script, style, textarea or
        // title is that element's content, not markup: its parent's inner HTML
        // covers it.)
        let text_only = |t: &str| matches!(t, "script" | "style" | "textarea" | "title");
        for &id in &known {
            let n = dom.get(id).expect("ids stay valid");
            let _ = n.to_text();
            if !n.parent().and_then(|p| p.tag_name()).is_some_and(text_only) {
                let outer = n.to_html();
                prop_assert_eq!(injected(&outer), 0, "{}", outer);
            }
            if let Some(t) = n.tag_name() {
                let inner = format!("<{t}>{}</{t}>", n.inner_html());
                prop_assert_eq!(injected(&inner), 0, "{}", inner);
            }
        }
    }
}

// --- the <noscript> content decision --------------------------------------
//
// Whether `<noscript>` shows in text, Markdown and links depends on how much
// text is inside `<noscript>` versus outside it. That is a property of the
// tree as it is now: a document edited into some shape reads like the
// document parsed from that shape's HTML.

/// Well-formed pieces, so the HTML of any edited tree parses back to the same
/// tree: no `<p>` (which nesting would re-parent), no stray end tags.
fn noscript_html() -> impl Strategy<Value = String> {
    let pieces = vec![
        "<div>",
        "</div>",
        "<section>",
        "</section>",
        "<noscript>",
        "</noscript>",
        "short ",
        "<span>a few words of text</span>",
        "<span>x</span>",
        "<a href=/x>go</a>",
        "<article><span>a good deal more text than the rest of this page holds</span></article>",
    ];
    proptest::collection::vec(proptest::sample::select(pieces), 0..14).prop_map(|v| v.concat())
}

fn fragment() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        "<noscript><article><span>The whole forum thread lives here, long enough to outweigh the shell.</span></article></noscript>",
        "<noscript><a href=/n>inside</a></noscript>",
        "<noscript>x</noscript>",
        "<span>Enable JavaScript</span>",
        "<div><span>a lot of visible words outside any noscript element at all</span></div>",
        "<section></section>",
    ])
}

#[derive(Debug, Clone)]
enum NoscriptOp {
    Remove(usize),
    SetText(usize, &'static str),
    Rename(usize, &'static str),
    AppendHtml(usize, &'static str),
    InsertHtmlBefore(usize, &'static str),
    InsertHtmlAfter(usize, &'static str),
    CreateNoscript(usize, usize),
    Move(usize, usize),
    MoveAfter(usize, usize),
    MoveFirst(usize, usize),
    MoveToEnd(usize),
    ReplaceWith(usize, usize),
    ReplaceWithHtml(usize, &'static str),
    SetHidden(usize, bool),
    ClearAttrs(usize),
    StripTags(&'static str),
    RemoveMatching(&'static str),
}

fn noscript_selector() -> impl Strategy<Value = &'static str> {
    proptest::sample::select(vec![
        "noscript",
        "article",
        "div",
        "section",
        "noscript > *",
        "[hidden]",
    ])
}

fn noscript_op() -> impl Strategy<Value = NoscriptOp> {
    let i = || any::<usize>();
    let words = || {
        proptest::sample::select(vec![
            "",
            "x",
            "short",
            "a good deal more text than the rest of this page holds",
        ])
    };
    prop_oneof![
        i().prop_map(NoscriptOp::Remove),
        (i(), words()).prop_map(|(a, s)| NoscriptOp::SetText(a, s)),
        (
            i(),
            proptest::sample::select(vec!["div", "noscript", "section"])
        )
            .prop_map(|(a, t)| NoscriptOp::Rename(a, t)),
        (i(), fragment()).prop_map(|(a, h)| NoscriptOp::AppendHtml(a, h)),
        (i(), fragment()).prop_map(|(a, h)| NoscriptOp::InsertHtmlBefore(a, h)),
        (i(), fragment()).prop_map(|(a, h)| NoscriptOp::InsertHtmlAfter(a, h)),
        (i(), i()).prop_map(|(a, b)| NoscriptOp::CreateNoscript(a, b)),
        (i(), i()).prop_map(|(a, b)| NoscriptOp::Move(a, b)),
        (i(), i()).prop_map(|(a, b)| NoscriptOp::MoveAfter(a, b)),
        (i(), i()).prop_map(|(a, b)| NoscriptOp::MoveFirst(a, b)),
        i().prop_map(NoscriptOp::MoveToEnd),
        (i(), i()).prop_map(|(a, b)| NoscriptOp::ReplaceWith(a, b)),
        (i(), fragment()).prop_map(|(a, h)| NoscriptOp::ReplaceWithHtml(a, h)),
        i().prop_map(NoscriptOp::ClearAttrs),
        noscript_selector().prop_map(NoscriptOp::StripTags),
        noscript_selector().prop_map(NoscriptOp::RemoveMatching),
        (i(), any::<bool>()).prop_map(|(a, h)| NoscriptOp::SetHidden(a, h)),
    ]
}

/// Apply `op` to a random attached node (text nodes included for `SetText`).
fn apply_noscript(dom: &mut Dom, op: &NoscriptOp) {
    let ids: Vec<NodeId> = dom.nodes().map(|n| n.id()).collect();
    let elements: Vec<NodeId> = dom
        .nodes()
        .filter(|n| n.is_element())
        .map(|n| n.id())
        .collect();
    let (Some(_), Some(_)) = (ids.first(), elements.first()) else {
        return;
    };
    let any = |i: usize| ids[i % ids.len()];
    let el = |i: usize| elements[i % elements.len()];
    match *op {
        NoscriptOp::Remove(a) => dom.remove(any(a)),
        NoscriptOp::SetText(a, s) => dom.set_text(any(a), s),
        NoscriptOp::Rename(a, t) => dom.rename(el(a), t),
        NoscriptOp::AppendHtml(a, h) => drop(dom.append_html(el(a), h)),
        NoscriptOp::InsertHtmlBefore(a, h) => drop(dom.insert_html_before(any(a), h)),
        NoscriptOp::InsertHtmlAfter(a, h) => drop(dom.insert_html_after(any(a), h)),
        NoscriptOp::CreateNoscript(a, b) => {
            if let Some(n) = dom.create_element("noscript") {
                let t = dom.create_text("a good deal more text than the rest of this page holds");
                dom.append_child(n, t);
                dom.append_child(el(a), n);
                let _ = b;
            }
        }
        NoscriptOp::Move(a, b) => drop(dom.append_child(el(a), any(b))),
        NoscriptOp::MoveAfter(a, b) => {
            let _ = dom.insert_after(any(a), any(b));
        }
        NoscriptOp::MoveFirst(a, b) => {
            let _ = dom.prepend_child(el(a), any(b));
        }
        NoscriptOp::MoveToEnd(a) => {
            let _ = dom.append_root(any(a));
        }
        NoscriptOp::ReplaceWith(a, b) => {
            let _ = dom.replace_with(any(a), any(b));
        }
        NoscriptOp::ReplaceWithHtml(a, h) => drop(dom.replace_with_html(any(a), h)),
        NoscriptOp::ClearAttrs(a) => {
            let _ = dom.remove_all_attrs(el(a));
        }
        #[cfg(feature = "query")]
        NoscriptOp::StripTags(sel) => {
            let _ = dom.strip_tags(sel);
        }
        #[cfg(feature = "query")]
        NoscriptOp::RemoveMatching(sel) => {
            let _ = dom.remove_matching(sel);
        }
        #[cfg(not(feature = "query"))]
        NoscriptOp::StripTags(sel) | NoscriptOp::RemoveMatching(sel) => {
            let _ = sel;
        }
        NoscriptOp::SetHidden(a, true) => dom.set_attr(el(a), "hidden", ""),
        NoscriptOp::SetHidden(a, false) => dom.remove_attr(el(a), "hidden"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2048, ..ProptestConfig::default() })]

    #[test]
    fn an_edited_document_reads_like_its_own_html(
        doc in noscript_html(),
        ops in proptest::collection::vec(noscript_op(), 1..8),
    ) {
        let mut dom = parse(&doc);
        for op in &ops {
            // Read in between, so a stale cached answer would be used.
            let _ = dom.to_text();
            apply_noscript(&mut dom, op);
        }
        let html = dom.to_html();
        let reparsed = parse(&html);
        // Skip documents whose HTML parses into a different tree (a text node
        // split in two, say): only the cached decision is under test.
        prop_assume!(reparsed.to_html() == html);
        prop_assert_eq!(dom.to_text(), reparsed.to_text(), "{}", html);
        #[cfg(feature = "markdown")]
        prop_assert_eq!(dom.to_markdown(), reparsed.to_markdown(), "{}", html);
        let links = |d: &Dom| -> Vec<(String, String)> {
            d.links(None).iter().map(|l| (l.url.clone(), l.text.clone())).collect()
        };
        prop_assert_eq!(links(&dom), links(&reparsed), "{}", html);
        let main = |d: &Dom| d.main_content().map(|n| n.to_html());
        prop_assert_eq!(main(&dom), main(&reparsed), "{}", html);
    }
}

#[test]
fn the_issue_repros_read_like_their_own_html() {
    let article = "<noscript><article><p>The whole forum thread lives here, long enough to \
                   outweigh the shell.</p></article></noscript>";
    let shell = "<p>Enable JavaScript</p>";
    let whole = parse(&format!("{shell}{article}"));
    assert!(whole.to_text().contains("forum thread"));

    // `insert_html_after` a parsed document with no noscript.
    let mut dom = parse(shell);
    let p = dom.root().unwrap().id();
    dom.insert_html_after(p, article);
    assert_eq!(dom.to_html(), whole.to_html());
    assert_eq!(dom.to_text(), whole.to_text());

    // `append_html` and `create_element`.
    let mut dom = parse(&format!("{shell}<div></div>"));
    let div = dom.find_by_tag("div").next().unwrap().id();
    dom.append_html(div, article);
    assert_eq!(dom.to_text(), parse(&dom.to_html()).to_text());
    let mut dom = parse(shell);
    let n = dom.create_element("noscript").unwrap();
    let t =
        dom.create_text("The whole forum thread lives here, long enough to outweigh the shell.");
    dom.append_child(n, t);
    dom.append_child(dom.root().unwrap().id(), n);
    assert_eq!(dom.to_text(), parse(&dom.to_html()).to_text());

    // `rename` a div that holds the article.
    let mut dom = parse(&format!(
        "{shell}<div><article><p>The whole forum thread lives here, long enough to outweigh \
         the shell.</p></article></div>"
    ));
    assert_eq!(
        dom.to_text(),
        "Enable JavaScript\n\nThe whole forum thread lives here, long enough to outweigh the shell."
    );
    let div = dom.find_by_tag("div").next().unwrap().id();
    dom.rename(div, "noscript");
    assert_eq!(dom.to_text(), whole.to_text());
    dom.rename(div, "div");
    assert_eq!(dom.to_text(), parse(&dom.to_html()).to_text());

    // `set_text` and `remove` move the balance too.
    let mut dom = parse(&format!("{shell}{article}"));
    let ns = dom.find_by_tag("noscript").next().unwrap().id();
    assert!(dom.to_text().contains("forum thread"));
    dom.set_text(ns, "x");
    assert_eq!(dom.to_text(), parse(&dom.to_html()).to_text());
    let mut dom = parse(&format!("{shell}{article}"));
    let ns = dom.find_by_tag("noscript").next().unwrap().id();
    dom.remove(ns);
    assert_eq!(dom.to_text(), "Enable JavaScript");
    let mut dom = parse(&format!("{shell}<noscript>x</noscript>"));
    let p = dom.find_by_tag("p").next().unwrap().id();
    dom.remove(p);
    assert_eq!(dom.to_text(), parse(&dom.to_html()).to_text());
}
