//! `NodeIterExt::attrs` allocates nothing per item: it borrows every value
//! from the document. Measured with a counting allocator, so this file holds
//! a single test (nothing else allocates while it measures).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use domq::{NodeIterExt, parse};

/// Counts allocations (including reallocations).
struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// What `run` returns, and how many allocations it made.
fn allocations(run: impl FnOnce() -> usize) -> (usize, usize) {
    let before = ALLOCATIONS.load(Relaxed);
    let found = run();
    (found, ALLOCATIONS.load(Relaxed) - before)
}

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
