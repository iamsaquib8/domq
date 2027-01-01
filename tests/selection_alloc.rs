//! `NodeIterExt::attrs` allocates nothing per item: it borrows every value
//! from the document. Measured with a counting allocator, so this file holds
//! a single test (nothing else allocates while it measures).

mod counting;

use counting::allocations;
use domq::{NodeIterExt, parse};

#[test]
fn attrs_borrow_every_value() {
    let dom = parse(&"<a href='/x' class=k>link</a><a>none</a>".repeat(1_000));

    assert_eq!(
        allocations(|| dom.find_by_tag("a").attrs("href").count()),
        (1_000, 0)
    );
    let root = dom.root().unwrap();
    let siblings = std::iter::successors(Some(root), |n| n.next_sibling());
    assert_eq!(allocations(|| siblings.attrs("class").count()), (1_000, 0));

    // A selection allocates for its query (the memo), never per match.
    #[cfg(feature = "query")]
    {
        let sel = domq::Selector::parse("a").unwrap();
        let (plain, query) = allocations(|| dom.select(&sel).count());
        assert_eq!(plain, 2_000);
        let (found, with_attrs) = allocations(|| dom.select(&sel).attrs("href").count());
        assert_eq!(found, 1_000);
        assert_eq!(with_attrs, query);
    }
}
