//! Differential property test: `resolve_url` against the `url` crate, which
//! implements the WHATWG URL standard.
//!
//! `url` is a dev-dependency only, so the runtime stays zero-dependency. The
//! two resolvers deliberately differ in a few places, all listed in the
//! `resolve_url` docs (#80). This file compares them only where the crate
//! promises browser behaviour, normalizes the two differences that are pure
//! serialization, and pins every remaining divergence as an example test, so
//! that changing one is a deliberate edit in the code, the docs and here.

use domq::resolve_url;
use proptest::prelude::*;
use url::Url;

/// The schemes WHATWG treats as special: with a host, the path is at least `/`.
fn is_special(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "ftp" | "ws" | "wss" | "file"
    )
}

/// `url` with the `/` a browser writes after a special-scheme host whose path
/// is empty (`https://cdn.example.com/`, where `resolve_url` writes none).
fn with_host_slash(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::from(url);
    };
    if !is_special(scheme) {
        return String::from(url);
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest.get(end..).is_some_and(|tail| tail.starts_with('/')) {
        return String::from(url);
    }
    let mut out = String::with_capacity(url.len() + 1);
    out.push_str(scheme);
    out.push_str("://");
    out.push_str(rest.get(..end).unwrap_or(rest));
    out.push('/');
    out.push_str(rest.get(end..).unwrap_or(""));
    out
}

/// `url` without an explicit default port, which WHATWG drops and
/// `resolve_url` keeps (`https://x.dev/`, where this crate writes
/// `https://x.dev:443/`).
fn without_default_port(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::from(url);
    };
    let default = match scheme.to_ascii_lowercase().as_str() {
        "http" => ":80",
        "https" => ":443",
        _ => return String::from(url),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end).unwrap_or(rest);
    let Some(host) = authority.strip_suffix(default) else {
        return String::from(url);
    };
    let mut out = String::with_capacity(url.len() - default.len());
    out.push_str(scheme);
    out.push_str("://");
    out.push_str(host);
    out.push_str(rest.get(end..).unwrap_or(""));
    out
}

/// Both serializations in the form the two sides agree on: the only
/// normalizations the differential test applies.
fn canonical(url: &str) -> String {
    without_default_port(&with_host_slash(url))
}

/// An absolute `http(s)` page URL: a mixed-case scheme, an ASCII host, an
/// optional port (the defaults included), a path that may hold dot segments,
/// and an optional query and fragment.
fn page_url() -> impl Strategy<Value = String> {
    (
        prop_oneof![Just("http"), Just("https"), Just("HTTP"), Just("HTTPS")],
        "[a-z][a-z0-9]{0,5}(\\.[a-z]{2,4}){1,2}",
        prop::option::of(prop_oneof![Just(80u16), Just(443), Just(8080), Just(21)]),
        proptest::collection::vec(
            prop_oneof![
                Just("a"),
                Just("b"),
                Just("dir"),
                Just("x.html"),
                Just("."),
                Just(".."),
                Just("%2e"),
                Just("%2E%2E"),
                Just("c d"),
                Just(";p=1"),
            ],
            0..4,
        ),
        prop::option::of("[a-z]{0,3}(=[a-z0-9]{0,3})?"),
        prop::option::of("[a-zA-Z]{0,5}"),
    )
        .prop_map(|(scheme, host, port, segments, query, fragment)| {
            let mut url = String::from(scheme);
            url.push_str("://");
            url.push_str(&host);
            if let Some(port) = port {
                url.push(':');
                url.push_str(&port.to_string());
            }
            url.push('/');
            url.push_str(&segments.join("/"));
            if let Some(query) = query {
                url.push('?');
                url.push_str(&query);
            }
            if let Some(fragment) = fragment {
                url.push('#');
                url.push_str(&fragment);
            }
            url
        })
}

/// A reference built from the pieces the issue names: `./`, `../`, `?`, `#`,
/// `//host`, backslashes, whitespace and tabs, and `data:`, `javascript:` and
/// `mailto:` URLs. Only ASCII characters both implementations encode the same
/// way are generated; the encoding divergences are pinned below.
fn reference() -> impl Strategy<Value = String> {
    prop_oneof![
        7 => composed_reference(),
        // Whole references, so that a host with no path is generated too: that
        // is the shape the two serializations disagree on (see
        // `with_host_slash`). Body pieces would be glued to the host, so they
        // cannot be composed here.
        3 => prop::sample::select(vec![
            String::from("//cdn.example.com"),
            String::from("//CDN.Example.COM"),
            String::from("https://cdn.example.com"),
            String::from("http://cdn.example.com:80"),
            String::from(""),
            String::from("?q"),
            String::from("#f"),
        ]),
    ]
}

/// The composed references: a prefix, a body, and optional query and fragment.
fn composed_reference() -> impl Strategy<Value = String> {
    let prefix = prop_oneof![
        Just(""),
        Just("."),
        Just("./"),
        Just("../"),
        Just("../../"),
        Just("/"),
        Just("//cdn.example.net/x/"),
        Just("//CDN.Example.NET/"),
        Just(r"\\evil.example\"),
        Just(r"\"),
        Just(" "),
        Just("\t"),
        Just("  "),
        Just("data:text/plain,"),
        Just("javascript:alert(1)"),
        Just("mailto:a@b.c"),
        Just("HTTPS://Other.Example/p/"),
        Just("http://other.example/p/"),
    ];
    let body = prop_oneof![
        Just(""),
        Just("a"),
        Just("b.html"),
        Just("a/b"),
        Just("a/./b"),
        Just("a/../b"),
        Just("."),
        Just(".."),
        Just("%2e%2e/x"),
        Just("a b"),
        Just("a\tb"),
        Just("x?q=1"),
        Just("x#f"),
        Just(";p"),
        Just("a:b"),
    ];
    let query = prop::option::of("[a-z]{0,3}");
    let fragment = prop::option::of("[a-zA-Z]{0,5}");
    (prefix, body, query, fragment).prop_map(|(prefix, body, query, fragment)| {
        let mut url = String::from(prefix);
        url.push_str(body);
        if let Some(query) = query {
            url.push('?');
            url.push_str(&query);
        }
        if let Some(fragment) = fragment {
            url.push('#');
            url.push_str(&fragment);
        }
        url
    })
}

proptest! {
    // 3,072 cases: the generated space is small, but the combinations are what
    // matter. The doc comment of the test says what it checks.
    #![proptest_config(ProptestConfig { cases: 3072, ..ProptestConfig::default() })]

    /// On the cases the crate promises browser behaviour for, `resolve_url` and
    /// the WHATWG parser agree after the normalizations listed in the
    /// `resolve_url` docs. References the `url` crate rejects outright are
    /// skipped: it validates, this crate does not.

    #[test]
    fn agrees_with_the_url_crate(base in page_url(), reference in reference()) {
        let Ok(parsed) = Url::parse(&base) else {
            return Err(TestCaseError::fail(format!("generated base {base:?} does not parse")));
        };
        let Ok(expected) = parsed.join(&reference) else {
            return Ok(());
        };
        let got = resolve_url(&base, &reference);
        prop_assert_eq!(
            canonical(&got),
            canonical(expected.as_str()),
            "base {:?}, reference {:?}: domq {:?}, url {:?}",
            base,
            reference,
            got,
            expected.as_str()
        );
    }
}

/// The divergences the `resolve_url` docs list, pinned on both sides: the left
/// of each row is what this crate returns, the right what the `url` crate (and
/// a browser) returns. Closing one means editing the code, the docs and this
/// table.
#[test]
fn intentional_divergences_are_pinned() {
    let cases = [
        // An empty path after a host stays empty; a browser adds `/`.
        (
            "https://x.dev/a",
            "//cdn.example.com",
            "https://cdn.example.com",
            "https://cdn.example.com/",
        ),
        (
            "https://x.dev/a",
            "https://cdn.example.com",
            "https://cdn.example.com",
            "https://cdn.example.com/",
        ),
        // Only spaces are percent-encoded.
        (
            "https://x.dev/a",
            "a<b>",
            "https://x.dev/a<b>",
            "https://x.dev/a%3Cb%3E",
        ),
        (
            "https://x.dev/a",
            "café",
            "https://x.dev/café",
            "https://x.dev/caf%C3%A9",
        ),
        // International hosts are not converted to punycode.
        (
            "https://x.dev/a",
            "https://bücher.example/x",
            "https://bücher.example/x",
            "https://xn--bcher-kva.example/x",
        ),
        // Default ports are kept.
        (
            "https://x.dev:443/a/b",
            "c",
            "https://x.dev:443/a/c",
            "https://x.dev/a/c",
        ),
        // A different special scheme with no `//` is kept as written.
        ("https://x.dev/a/b", "http:foo", "http:foo", "http://foo/"),
        // An empty host stays empty.
        ("https://x.dev/a", "http:///x", "http:///x", "http://x/"),
        // ... while the same scheme as the base's is relative, as a browser
        // reads it: not a divergence.
        (
            "https://x.dev/a/b",
            "https:foo",
            "https://x.dev/a/foo",
            "https://x.dev/a/foo",
        ),
    ];
    for (base, reference, want, browser) in cases {
        assert_eq!(resolve_url(base, reference), want, "domq: {reference:?}");
        let parsed = Url::parse(base).unwrap_or_else(|e| panic!("{base:?}: {e}"));
        let joined = parsed
            .join(reference)
            .unwrap_or_else(|e| panic!("{reference:?}: {e}"));
        assert_eq!(joined.as_str(), browser, "url crate: {reference:?}");
    }
}
