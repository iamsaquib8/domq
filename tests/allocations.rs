//! Allocation budgets for parsing and selection. Keep this a single test:
//! the counting allocator is global to this binary.

mod counting;

use counting::allocations;
use domq::parse;

/// Build the input before measuring, and keep the tree for a separate query.
fn check(name: &str, html: &str, links: usize) -> usize {
    let (dom, calls) = allocations(|| parse(html));
    assert!(calls < 40, "{name}: parse made {calls} allocations");
    assert_eq!(dom.find_by_tag("a").count(), links, "{name}");

    #[cfg(feature = "query")]
    {
        // A compiled, simple selector can walk the whole tree without allocating.
        let selector = domq::Selector::parse("a[href]").unwrap();
        let (found, query) = allocations(|| dom.select(&selector).count());
        assert_eq!(found, links, "{name}");
        assert_eq!(query, 0, "{name}: select allocated");
    }
    calls
}

#[test]
fn allocations_stay_bounded() {
    // Mirror the five shapes in benchmarks/src/lib.rs. Close the list items
    // explicitly so growing recovery diagnostics don't affect the comparison.
    let section = "<section class='post'><h2>Title &amp; more</h2>\
                   <p>Some <a href='/p'>linked</a> and <em>formatted</em> text.</p>\
                   <ul><li>One</li><li>Two</li></ul><!--comment--></section>";
    let small = check("small", section, 1);
    check("medium", &section.repeat(60), 60);
    let large = check("large", &section.repeat(1200), 1200);
    // Allow a couple of arena resizes across a 1200-fold increase in nodes.
    assert!(
        large <= small + 2,
        "parse allocations: small {small}, large {large}"
    );

    let prose = format!(
        "<p>{}<a href='/p'>more</a></p>",
        "long stretches of text ".repeat(90)
    );
    check("text-heavy", &prose.repeat(240), 240);

    // Leave off </td> and </tr> as in the table benchmark.
    let row = "<tr class='row'><td>1<td>Item<td>North<td>2<td>3<td><a href='/p'>view</a>";
    check(
        "table-heavy",
        &format!("<table>{}</table>", row.repeat(4000)),
        4000,
    );
}
