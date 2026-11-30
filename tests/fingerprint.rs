//! `Dom::fingerprint`, `simhash` and `hamming`: stable values, near
//! duplicates close, different pages far.

use domq::{hamming, parse, simhash};

const NEWS: &str = include_str!("pages/reader/news.html");

const PAGES: &[(&str, &str)] = &[
    ("news", NEWS),
    (
        "blog-comments",
        include_str!("pages/reader/blog-comments.html"),
    ),
    ("docs", include_str!("pages/reader/docs.html")),
    ("product", include_str!("pages/reader/product.html")),
    ("listing", include_str!("pages/reader/listing.html")),
    ("blog", include_str!("pages/blog.html")),
    ("docs-page", include_str!("pages/docs.html")),
];

fn fp(html: &str) -> u64 {
    parse(html).fingerprint()
}

/// `NEWS` with `from` replaced by `to`, which must be there.
fn edit(from: &str, to: &str) -> String {
    assert!(NEWS.contains(from), "{from}");
    NEWS.replacen(from, to, 1)
}

/// The algorithm is documented as stable: these values must never change.
/// They were computed by a separate implementation (in Python) written from
/// `simhash`'s documentation alone.
#[test]
fn values_are_stable() {
    for (text, value) in [
        (
            "The quick brown fox jumps over the lazy dog.",
            0x0d2d_bd69_8907_3266,
        ),
        ("hello", 0x16fe_05a1_c75b_cd0f),
        ("hello world", 0x05cb_5851_12be_1151),
        ("Ünïcödé wörds, straße", 0xde16_c406_4aaf_c63a),
        ("東京都の天気", 0x8291_02d2_5c22_0041),
    ] {
        assert_eq!(simhash(text), value, "{text:?}: {:#x}", simhash(text));
    }
}

#[test]
fn words_ignore_case_and_punctuation() {
    let a = simhash("Arena trees: fast, small; and safe!");
    assert_eq!(a, simhash("arena TREES -- fast small and safe"));
    assert_eq!(
        a,
        simhash("  arena\ttrees\u{a0}fast\u{2014}small “and” safe…")
    );
    // ASCII case only: no Unicode tables, so no Unicode case folding.
    assert_ne!(simhash("École"), simhash("école"));
    assert_eq!(simhash("ÉCOLE normale"), simhash("ÉcolE NORMALE"));
    // CJK characters are words of their own.
    assert_eq!(simhash("東京 都"), simhash("東京都"));
    assert_eq!(simhash("東京都、天気"), simhash("東京都天気"));
    // No words.
    for empty in ["", "   ", "--- !!! ...", "\u{3000}「」"] {
        assert_eq!(simhash(empty), 0, "{empty:?}");
    }
}

#[test]
fn hamming_counts_differing_bits() {
    assert_eq!(hamming(0, 0), 0);
    assert_eq!(hamming(1, 0), 1);
    assert_eq!(hamming(u64::MAX, 0), 64);
    assert_eq!(hamming(0xf0, 0x0f), 8);
}

#[test]
fn boilerplate_does_not_count() {
    let base = fp(NEWS);
    // Another menu, a promo box, a different footer: the article is the same.
    let chrome = NEWS
        .replacen(
            "<body",
            "<body><nav><a href=/x>Extra menu</a> <a href=/y>More</a></nav>\
             <div class=promo><p>Subscribe to the newsletter for weekly deals and trail reports!</p></div",
            1,
        )
        .replace("All rights reserved.", "Some rights reserved, others not.");
    assert_eq!(fp(&chrome), base);
    // Tracking parameters on the links change no text.
    let tracked = NEWS.replace("href=\"/", "href=\"/?utm_source=feed&amp;utm_medium=rss#/");
    assert_eq!(fp(&tracked), base);
}

#[test]
fn near_duplicates_are_close() {
    let base = fp(NEWS);
    let edits = [
        // A corrected number.
        edit("voted 31 to 9", "voted 30 to 10"),
        // A reworded phrase.
        edit("Thursday evening", "Thursday night"),
        // A sentence dropped.
        edit(
            " Timetables are expected to be published in mid-April, and the first buses will run on the night of 3 May.",
            "",
        ),
        // An editor's note added.
        edit(
            "<p>The council will review",
            "<p>Update: this story was corrected on 4 April.</p><p>The council will review",
        ),
    ];
    for (i, html) in edits.iter().enumerate() {
        let d = hamming(base, fp(html));
        eprintln!("edit {i}: {d} bits");
        assert!(d <= 6, "edit {i}: {d} bits");
    }
}

#[test]
fn different_pages_are_far() {
    let fps: Vec<(&str, u64)> = PAGES.iter().map(|&(n, h)| (n, fp(h))).collect();
    let mut closest = 64;
    for (i, &(a, fa)) in fps.iter().enumerate() {
        for &(b, fb) in &fps[i + 1..] {
            let d = hamming(fa, fb);
            eprintln!("{a} vs {b}: {d} bits");
            closest = closest.min(d);
        }
    }
    assert!(closest >= 20, "closest pair: {closest} bits");
}

#[test]
fn pages_without_an_article() {
    // The document's own text when there is no main content element.
    let links = "<nav><a href=/>Home</a> <a href=/blog>Blog</a> <a href=/about>About</a></nav>";
    assert_eq!(fp(links), simhash("Home Blog About"));
    let fragment = "<p>An arena stores every node in one vector, and links them by index.</p>\
                    <p>Traversal is cheap, removal is a flag, and nothing is reference-counted.</p>";
    assert_eq!(fp(fragment), simhash(&parse(fragment).to_text()));
    assert_eq!(fp(""), 0);
    assert_eq!(fp("<script>var x = 1;</script>"), 0);
}

#[test]
fn deep_and_large_documents() {
    let deep = format!("{}<p>{}</p>", "<div>".repeat(50_000), "word ".repeat(10));
    let _ = fp(&deep);
    let long = "lorem ipsum dolor sit amet ".repeat(20_000);
    let a = simhash(&long);
    assert_eq!(a, simhash(&format!("{long} ")));
    let _ = fp(include_str!("pages/messy.html"));
}
