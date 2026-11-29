//! URL reference resolution (`resolve_url`, RFC 3986 §5) and `srcset`
//! handling (`resolve_srcset`).

use domq::{resolve_srcset, resolve_url};

/// The normal and abnormal examples from RFC 3986 §5.4.
#[test]
fn rfc3986_examples() {
    let base = "http://a/b/c/d;p?q";
    let cases = [
        // §5.4.1 normal examples
        ("g:h", "g:h"),
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g#s", "http://a/b/c/g#s"),
        ("g?y#s", "http://a/b/c/g?y#s"),
        (";x", "http://a/b/c/;x"),
        ("g;x", "http://a/b/c/g;x"),
        ("g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../", "http://a/"),
        ("../../g", "http://a/g"),
        // §5.4.2 abnormal examples
        ("../../../g", "http://a/g"),
        ("../../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        (".g", "http://a/b/c/.g"),
        ("g..", "http://a/b/c/g.."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("./g/.", "http://a/b/c/g/"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("g?y/./x", "http://a/b/c/g?y/./x"),
        ("g?y/../x", "http://a/b/c/g?y/../x"),
        ("g#s/./x", "http://a/b/c/g#s/./x"),
        ("g#s/../x", "http://a/b/c/g#s/../x"),
        // RFC 3986 allows `http:g` for strict parsers; browsers read a special
        // scheme that matches the base's as relative.
        ("http:g", "http://a/b/c/g"),
    ];
    for (reference, want) in cases {
        assert_eq!(
            resolve_url(base, reference),
            want,
            "resolving {reference:?}"
        );
    }
}

#[test]
fn host_only_base() {
    assert_eq!(resolve_url("https://x.dev", "a/b"), "https://x.dev/a/b");
    assert_eq!(resolve_url("https://x.dev", "/a"), "https://x.dev/a");
    assert_eq!(resolve_url("https://x.dev", "?q"), "https://x.dev?q");
}

#[test]
fn schemeless_base_leaves_reference_alone() {
    assert_eq!(resolve_url("/docs/", "a.html"), "a.html");
    assert_eq!(resolve_url("", " ../x "), "../x");
}

#[test]
fn whitespace_is_cleaned_like_a_browser() {
    let base = "https://x.dev/a/";
    assert_eq!(resolve_url(base, "  b.html\n"), "https://x.dev/a/b.html");
    // Tabs and line breaks inside a URL are dropped.
    assert_eq!(resolve_url(base, "b\n.ht\tml"), "https://x.dev/a/b.html");
    assert_eq!(resolve_url(" https://x.dev/a/ ", "c"), "https://x.dev/a/c");
}

#[test]
fn base_fragment_is_ignored() {
    assert_eq!(resolve_url("https://x.dev/p#frag", "q"), "https://x.dev/q");
    assert_eq!(
        resolve_url("https://x.dev/p?a#frag", ""),
        "https://x.dev/p?a"
    );
}

#[test]
fn other_schemes_pass_through() {
    let base = "https://x.dev/";
    assert_eq!(resolve_url(base, "mailto:a@b.c"), "mailto:a@b.c");
    assert_eq!(
        resolve_url(base, "javascript:void(0)"),
        "javascript:void(0)"
    );
    assert_eq!(
        resolve_url(base, "data:text/plain,hi"),
        "data:text/plain,hi"
    );
    // Not a scheme: `/` before the colon.
    assert_eq!(resolve_url(base, "a/b:c"), "https://x.dev/a/b:c");
}

/// Opaque paths — a non-special scheme with no `//` authority and a path that
/// does not start with `/` — are not hierarchical, so browsers keep `.` and
/// `..` in them (#71).
#[test]
fn opaque_paths_are_kept_verbatim() {
    let base = "https://example.com/a/b?q#f";
    for url in [
        "data:text/plain,a/../b",
        "data:text/plain,a/./b",
        "data:image/svg+xml,<svg><path d='M0/./1'/></svg>",
        "data:text/plain,a b/../c",
        "javascript:void(0)/../x",
        "javascript:a/./b",
        "mailto:x/../y@z",
        "mailto:a/./b@c?subject=x/../y",
        "urn:a/./b/../c",
        "urn:isbn:0-486-27557-4",
        "tel:1234567890",
        "foo:",
    ] {
        assert_eq!(resolve_url(base, url), url, "resolving {url:?}");
        assert_eq!(resolve_url("", url), url, "{url:?} without a base");
    }
    // Only the scheme is lower-cased, and spaces are encoded in the query and
    // fragment as in any URL, but not in the path.
    assert_eq!(resolve_url(base, "MAILTO:X/../Y@Z"), "mailto:X/../Y@Z");
    assert_eq!(
        resolve_url(base, "data:text/plain,a b/../c?d e#f g"),
        "data:text/plain,a b/../c?d%20e#f%20g"
    );
    // A non-special scheme with a path that starts with `/`, or with an
    // authority, is hierarchical: dot segments go.
    assert_eq!(resolve_url(base, "foo:/a/../b"), "foo:/b");
    assert_eq!(resolve_url(base, "foo://h/a/./b/../c"), "foo://h/a/c");
    // A fragment or query on an opaque base keeps its path too.
    assert_eq!(resolve_url("about:blank", "#x"), "about:blank#x");
    assert_eq!(
        resolve_url("data:text/plain,a/../b", "#x"),
        "data:text/plain,a/../b#x"
    );
}

/// Rows modeled on the web-platform-tests `urltestdata.json` suite that
/// browsers run against the WHATWG URL standard (#109).
#[test]
fn whatwg_url_rows() {
    let page = "https://example.com/dir/page.html?x=1#frag";
    let wpt = "http://example.org/foo/bar"; // urltestdata's usual base
    let cases = [
        // The scheme is always lower-cased, the host in special schemes.
        (page, "HTTP://A.COM/x", "http://a.com/x"),
        (wpt, "http://ExAmPlE.CoM/x", "http://example.com/x"),
        (
            wpt,
            "HTTPS://User:Pass@EXAMPLE.com:8080/P",
            "https://User:Pass@example.com:8080/P",
        ),
        (wpt, "FILE://HOST/X", "file://host/X"),
        // Other hosts are opaque: only the scheme changes.
        (wpt, "SC://EXAMPLE.com/X", "sc://EXAMPLE.com/X"),
        // A special scheme that matches the base's, with no `//`, is relative.
        (page, "https:foo", "https://example.com/dir/foo"),
        (page, "HTTPS:foo", "https://example.com/dir/foo"),
        (wpt, "http:foo.com", "http://example.org/foo/foo.com"),
        (
            wpt,
            "http:example.com/",
            "http://example.org/foo/example.com/",
        ),
        (wpt, "http:/example.com/", "http://example.org/example.com/"),
        (wpt, "http::@c:29", "http://example.org/foo/:@c:29"),
        (wpt, "http:", "http://example.org/foo/bar"),
        (wpt, "http:?q", "http://example.org/foo/bar?q"),
        (wpt, "http://example.com/x", "http://example.com/x"),
        // ... but not in other schemes.
        ("foo://h/p", "foo:bar", "foo:bar"),
        (
            wpt,
            "madeupscheme:/example.com/",
            "madeupscheme:/example.com/",
        ),
        (wpt, "mailto:/example.com/", "mailto:/example.com/"),
        (wpt, "data:/example.com/", "data:/example.com/"),
        (wpt, "javascript:/example.com/", "javascript:/example.com/"),
        (
            wpt,
            "ssh://example.com/foo/bar.git",
            "ssh://example.com/foo/bar.git",
        ),
        (wpt, "data:text/html,test#test", "data:text/html,test#test"),
        // `%2e` is a `.` in a dot segment, in any case; not inside a name.
        (page, "%2e%2e/x", "https://example.com/x"),
        (page, "%2E%2E/x", "https://example.com/x"),
        (page, ".%2e/x", "https://example.com/x"),
        (page, "%2e./x", "https://example.com/x"),
        (page, "%2e/x", "https://example.com/dir/x"),
        (wpt, "http://example.com/foo/%2e", "http://example.com/foo/"),
        (
            wpt,
            "http://example.com/foo/%2e%2",
            "http://example.com/foo/%2e%2",
        ),
        (
            wpt,
            "http://example.com/foo/%2e./%2e%2e/.%2e/%2e.bar",
            "http://example.com/%2e.bar",
        ),
        (wpt, "http://www/foo%2Ehtml", "http://www/foo%2Ehtml"),
        (wpt, "http://example.com////../..", "http://example.com//"),
        (
            wpt,
            "http://example.com/foo/bar//../..",
            "http://example.com/foo/",
        ),
        (wpt, "/a%2fc", "http://example.org/a%2fc"),
        // Spaces in the path, query and fragment are percent-encoded.
        (page, "https://x.com/a b", "https://x.com/a%20b"),
        (page, "a b?c d", "https://example.com/dir/a%20b?c%20d"),
        (wpt, "/a/ /c", "http://example.org/a/%20/c"),
        (
            wpt,
            "http://f:21/ b ? d # e ",
            "http://f:21/%20b%20?%20d%20#%20e",
        ),
        ("https://x.com/a b", "#c", "https://x.com/a%20b#c"),
        // The base is read the same way.
        ("HTTP://X.COM/a/./b/../c", "#d", "http://x.com/a/c#d"),
    ];
    for (base, input, want) in cases {
        assert_eq!(
            resolve_url(base, input),
            want,
            "resolving {input:?} against {base:?}"
        );
    }
}

/// An absolute reference does not need a base, so it is normalized the same
/// way without one; a relative reference that cannot be anchored is returned
/// as written.
#[test]
fn absolute_references_are_normalized_without_a_base() {
    for base in ["", "/docs/"] {
        assert_eq!(
            resolve_url(base, "HTTP://A.COM/x/../y z"),
            "http://a.com/y%20z"
        );
        assert_eq!(resolve_url(base, "https:foo"), "https:foo");
        assert_eq!(resolve_url(base, "a b/../c"), "a b/../c");
    }
}

#[test]
fn backslashes_are_slashes_in_special_schemes() {
    // Browsers read `\` as `/` in http(s), ftp, ws(s) and file URLs, so these
    // leave the page's host.
    let base = "https://a.example/b/c";
    let cases = [
        (r"\\evil.example\x", "https://evil.example/x"),
        (r"/\evil.example/x", "https://evil.example/x"),
        (r"\/evil.example/x", "https://evil.example/x"),
        (r"\x\y", "https://a.example/x/y"),
        (r"a\b", "https://a.example/b/a/b"),
        (r"a\..\b", "https://a.example/b/b"),
        // Ends the authority, so this is evil.example, not a user name.
        (
            r"https://evil.example\@good.example/",
            "https://evil.example/@good.example/",
        ),
        (r"HTTPS:\\X.example\p", "https://x.example/p"),
        (r"ws:\\h\p", "ws://h/p"),
        (r"file:\\server\share", "file://server/share"),
        // Not in the query or fragment.
        (r"p\q?x\y#z\w", r"https://a.example/b/p/q?x\y#z\w"),
        (r"#f\g", r"https://a.example/b/c#f\g"),
        (r"?\x", r"https://a.example/b/c?\x"),
        // Not in other schemes, whatever the base.
        (r"mailto:a\b", r"mailto:a\b"),
        (r"foo://h/a\b", r"foo://h/a\b"),
        // Not a scheme: `\` before the colon.
        (r"a\b:c", "https://a.example/b/a/b:c"),
    ];
    for (reference, want) in cases {
        assert_eq!(
            resolve_url(base, reference),
            want,
            "resolving {reference:?}"
        );
    }
    for base in ["http://a/b", "ftp://a/b", "wss://a/b", "file:///a/b"] {
        let host = resolve_url(base, r"\\evil\x");
        assert!(host.ends_with("://evil/x"), "{base}: {host}");
    }
    // A special-scheme base with backslashes is read the same way.
    assert_eq!(
        resolve_url(r"https:\\a.example\b\c", "d"),
        "https://a.example/b/d"
    );
    // Relative references against other schemes keep them.
    assert_eq!(resolve_url("foo://h/p/q", r"a\b"), r"foo://h/p/a\b");
    assert_eq!(resolve_url(r"foo://h\p", "x"), r"foo://h\p/x");
    // Without a base scheme, only a reference with a special scheme of its own
    // can be told apart.
    assert_eq!(resolve_url("", r"\\evil\x"), r"\\evil\x");
    assert_eq!(resolve_url("/docs/", r"http:\\evil\x"), "http://evil/x");
}

#[test]
fn never_panics_on_odd_input() {
    for s in [
        "",
        ":",
        "::",
        "//",
        "///",
        "?",
        "#",
        "a:",
        ":a",
        "..",
        "/..",
        "🦀:x",
        "x:🦀",
        "http://",
        "http:///x",
        "\u{0}",
        "%",
        "\\\\x",
    ] {
        let _ = resolve_url(s, s);
        let _ = resolve_url("http://a/b", s);
        let _ = resolve_url(s, "http://a/b");
        let _ = resolve_srcset(s, s);
    }
}

#[test]
fn srcset() {
    assert_eq!(
        resolve_srcset("https://x.dev/p/", "a.png 1x, /b.png 2x"),
        "https://x.dev/p/a.png 1x, https://x.dev/b.png 2x"
    );
}

#[test]
fn srcset_urls_may_contain_commas() {
    // Cloudinary-style URLs: commas are part of the URL, not separators.
    let srcset = "https://c.io/up/c_fill,w_300/a.jpg 300w, https://c.io/up/c_fill,w_600/a.jpg 600w";
    assert_eq!(resolve_srcset("https://x.dev/", srcset), srcset);
    assert_eq!(
        resolve_srcset("https://x.dev/", "/c_fill,w_300/a.jpg 300w,/b.jpg 600w"),
        "https://x.dev/c_fill,w_300/a.jpg 300w, https://x.dev/b.jpg 600w"
    );
    assert_eq!(
        resolve_srcset("https://x.dev/", "data:image/png;base64,AAAA 1x"),
        "data:image/png;base64,AAAA 1x"
    );
}

#[test]
fn srcset_trailing_and_empty_candidates() {
    // A trailing comma ends the URL; it is not an empty candidate that would
    // resolve to the base.
    assert_eq!(
        resolve_srcset("https://x.dev/", "a.png 1x,"),
        "https://x.dev/a.png 1x"
    );
    assert_eq!(
        resolve_srcset("https://x.dev/", "a.png,"),
        "https://x.dev/a.png"
    );
    assert_eq!(
        resolve_srcset("https://x.dev/", " , ,a.png,, b.png 2x ,"),
        "https://x.dev/a.png, https://x.dev/b.png 2x"
    );
    assert_eq!(resolve_srcset("https://x.dev/", " , "), "");
    assert_eq!(resolve_srcset("https://x.dev/", ""), "");
}

#[test]
fn srcset_descriptors_keep_parentheses() {
    // Descriptors run to the next comma outside parentheses.
    assert_eq!(
        resolve_srcset("https://x.dev/", "a.png (x, y) 1x, b.png"),
        "https://x.dev/a.png (x, y) 1x, https://x.dev/b.png"
    );
    assert_eq!(
        resolve_srcset("https://x.dev/", "a.png\t\n 2x"),
        "https://x.dev/a.png 2x"
    );
}

#[test]
fn base_dot_segments_and_hostless_double_slash_paths() {
    // The base's own dot segments are removed before its directory is taken.
    assert_eq!(
        resolve_url("https://example.com/a/%2e%2e", "child"),
        "https://example.com/child"
    );
    assert_eq!(
        resolve_url("https://example.com/a/..", "child"),
        "https://example.com/child"
    );
    assert_eq!(
        resolve_url("https://example.com/a/b/.", "c"),
        "https://example.com/a/b/c"
    );
    // An opaque base path is not made of segments.
    assert_eq!(resolve_url("data:a/../b", "#x"), "data:a/../b#x");
    // A host-less path that starts `//` after dot removal keeps a `/.` so it
    // does not read back as a host.
    assert_eq!(resolve_url("", "foo:/%2e//host/path"), "foo:/.//host/path");
    assert_eq!(resolve_url("", "foo:/.//host/path"), "foo:/.//host/path");
    assert_eq!(resolve_url("", "foo://host/path"), "foo://host/path");
}
