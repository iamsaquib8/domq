//! End-to-end tests: run the real `domq` binary.

use std::io::Write;
use std::process::{Command, Stdio};

const PAGE: &str = r#"<!doctype html>
<html><head><title>T</title><base href="https://example.com/blog/"></head>
<body>
<nav><a href="/">Home</a></nav>
<article>
  <h1 class=title>Hello &amp; welcome</h1>
  <p>First <a href="post-1.html">post</a>.</p>
  <ul><li>one<li>two</ul>
  <img src="img/a.png" alt="">
</article>
<footer><a href="https://other.dev/x">x</a></footer>
</body></html>"#;

fn domq(args: &[&str], stdin: &str) -> (String, String, i32) {
    domq_bytes(args, stdin.as_bytes())
}

fn domq_bytes(args: &[&str], stdin: &[u8]) -> (String, String, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn domq");
    // The binary may exit before reading stdin (usage errors do), closing the
    // pipe under us; that's fine.
    if let Err(e) = child.stdin.take().expect("stdin").write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    let out = child.wait_with_output().expect("wait");
    (
        String::from_utf8(out.stdout).expect("utf8 stdout"),
        String::from_utf8(out.stderr).expect("utf8 stderr"),
        out.status.code().unwrap_or(-1),
    )
}

fn ok(args: &[&str], stdin: &str) -> String {
    let (out, err, code) = domq(args, stdin);
    assert_eq!(code, 0, "stderr: {err}");
    out
}

#[test]
fn exit_status_is_opt_in_and_tracks_matches() {
    let (out, err, code) = domq(&[".missing"], PAGE);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));

    let (out, err, code) = domq(&["--exit-status", ".missing"], PAGE);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 1));

    assert_eq!(domq(&["--exit-status", "h1"], PAGE).2, 0);
    assert_eq!(domq(&["--exit-status", "-t", "h1"], PAGE).2, 0);
    assert_eq!(domq(&["--exit-status", "-t", ".missing"], PAGE).2, 1);
    assert_eq!(domq(&["--exit-status", "-a", "href", "a[href]"], PAGE).2, 0);
    assert_eq!(domq(&["--exit-status", "-a", "href", "h1"], PAGE).2, 1);

    let (out, _, code) = domq(&["--exit-status", "-c", ".missing"], PAGE);
    assert_eq!((out.as_str(), code), ("0\n", 1));
    assert_eq!(domq(&["-c", ".missing"], PAGE).2, 0);

    assert_eq!(domq(&["--exit-status", "--links", "a"], PAGE).2, 0);
    assert_eq!(domq(&["--exit-status", "--links", "img"], PAGE).2, 1);
    assert_eq!(
        domq(&["--exit-status", "-e", "title=h1", "article"], PAGE).2,
        0
    );

    let (out, _, code) = domq(&["--exit-status", "-e", "title=h1", ".missing"], PAGE);
    assert_eq!((out.as_str(), code), ("[]\n", 1));
}

#[test]
fn exit_status_tracks_extracted_values() {
    let html = "<p>a</p><p></p><p> </p>";
    // Unscoped: one object, a match only when some field has a value.
    let (out, _, code) = domq(&["--exit-status", "-e", "x=h1"], html);
    assert_eq!((out.as_str(), code), ("{\"x\":null}\n", 1));
    let (out, _, code) = domq(&["--exit-status", "-e", "x=h1[]", "-e", "y=p@id"], html);
    assert_eq!((out.as_str(), code), ("{\"x\":[],\"y\":null}\n", 1));
    assert_eq!(domq(&["-e", "x=h1"], html).2, 0);
    assert_eq!(
        domq(&["--exit-status", "-e", "x=h1", "-e", "y=p"], html).2,
        0
    );
    assert_eq!(domq(&["--exit-status", "-e", "x=p[]"], html).2, 0);
    // An empty string is a value, unless `-w` skips it.
    assert_eq!(domq(&["--exit-status", "-e", "x=p:empty"], html).2, 0);
    let (out, _, code) = domq(
        &["--exit-status", "-w", "-e", "x=p:not(:first-child)"],
        html,
    );
    assert_eq!((out.as_str(), code), ("{\"x\":null}\n", 1));

    // Scoped: the same rule over every object, so no scope match is no value.
    let cards = "<div class=card><h2>A</h2></div><div class=card></div>";
    assert_eq!(domq(&["--exit-status", ".card", "-e", "n=h2"], cards).2, 0);
    let (out, _, code) = domq(&["--exit-status", ".card", "-e", "p=.price"], cards);
    assert_eq!((out.as_str(), code), ("[{\"p\":null},{\"p\":null}]\n", 1));
    let (out, _, code) = domq(
        &["--exit-status", "--jsonl", ".card", "-e", "p=.price[]"],
        cards,
    );
    assert_eq!((out.as_str(), code), ("{\"p\":[]}\n{\"p\":[]}\n", 1));
    let (out, _, code) = domq(&["--exit-status", ".missing", "-e", "n=h2"], cards);
    assert_eq!((out.as_str(), code), ("[]\n", 1));
    assert_eq!(domq(&[".card", "-e", "p=.price"], cards).2, 0);
}

#[test]
fn exit_status_tracks_text_after_ignoring_whitespace() {
    let whitespace = "<span>   </span>";
    assert_eq!(
        domq(&["--exit-status", "-w", "-t", "span"], whitespace).2,
        1
    );
    assert_eq!(
        domq(&["--exit-status", "-w", "-m", "span"], whitespace).2,
        1
    );

    let text = "<span>visible</span>";
    assert_eq!(domq(&["--exit-status", "-w", "-t", "span"], text).2, 0);
    assert_eq!(domq(&["--exit-status", "-w", "-m", "span"], text).2, 0);
}

#[test]
fn selects_elements_as_html() {
    assert_eq!(ok(&["li"], PAGE), "<li>one</li>\n<li>two</li>\n");
}

#[test]
fn selector_words_are_joined() {
    assert_eq!(ok(&["ul", ">", "li:last-child"], PAGE), "<li>two</li>\n");
}

#[test]
fn attribute_output() {
    assert_eq!(
        ok(&["-a", "href", "a"], PAGE),
        "/\npost-1.html\nhttps://other.dev/x\n"
    );
}

#[test]
fn attribute_without_selector_searches_everything() {
    assert_eq!(ok(&["-a", "src"], PAGE), "img/a.png\n");
}

#[test]
fn base_resolves_urls() {
    assert_eq!(
        ok(&["-b", "https://site.dev/a/b", "-a", "href", "a"], PAGE),
        "https://site.dev/\nhttps://site.dev/a/post-1.html\nhttps://other.dev/x\n"
    );
}

#[test]
fn detect_base_uses_base_tag() {
    assert_eq!(
        ok(&["-B", "-a", "href", "article a"], PAGE),
        "https://example.com/blog/post-1.html\n"
    );
}

#[test]
fn base_href_is_resolved_once() {
    let html = r#"<head><base href="sub/"></head><a href="x">x</a>"#;
    let both = ["-B", "-b", "http://e.com/a/"];
    // Not against itself (`…/a/sub/sub/`): against `--base`, as `-B` reads it.
    assert_eq!(
        ok(&[&both[..], &["-a", "href", "base, a"]].concat(), html),
        "http://e.com/a/sub/\nhttp://e.com/a/sub/x\n"
    );
    assert_eq!(
        ok(&[&both[..], &["--links"]].concat(), html),
        "http://e.com/a/sub/x\tx\n"
    );
    // `-b` alone: everything, `<base href>` included, against `--base`.
    assert_eq!(
        ok(&["-b", "http://e.com/a/", "-a", "href", "base, a"], html),
        "http://e.com/a/sub/\nhttp://e.com/a/x\n"
    );
    // `-B` alone: no document URL to resolve `<base href>` against.
    assert_eq!(ok(&["-B", "-a", "href", "base"], html), "sub/\n");
    // An absolute `<base href>` stays as it is.
    assert_eq!(
        ok(&[&both[..], &["-a", "href", "base, a"]].concat(), PAGE),
        "https://example.com/blog/\nhttps://example.com/\nhttps://example.com/blog/post-1.html\n\
         https://other.dev/x\n"
    );
}

#[test]
fn base_keeps_commas_inside_srcset_urls() {
    let html = r#"<img srcset="https://c.io/up/c_fill,w_300/a.jpg 300w, https://c.io/up/c_fill,w_600/a.jpg 600w">"#;
    assert_eq!(
        ok(&["-b", "https://x.dev/", "-a", "srcset", "img"], html),
        "https://c.io/up/c_fill,w_300/a.jpg 300w, https://c.io/up/c_fill,w_600/a.jpg 600w\n"
    );
    // A trailing comma is not an extra (empty) candidate.
    assert_eq!(
        ok(
            &["-b", "https://x.dev/", "-a", "srcset", "img"],
            r#"<img srcset="a.png 1x,">"#
        ),
        "https://x.dev/a.png 1x\n"
    );
}

#[test]
fn base_resolves_object_data_only() {
    let html = r#"<object data="chart.svg"></object><div data="x.svg"></div>"#;
    assert_eq!(
        ok(&["-b", "https://e.com/a/", "object"], html),
        "<object data=\"https://e.com/a/chart.svg\"></object>\n"
    );
    // `data` is a URL only on `<object>`.
    assert_eq!(
        ok(&["-b", "https://e.com/a/", "div"], html),
        "<div data=\"x.svg\"></div>\n"
    );
    let detected = r#"<base href="https://e.com/b/"><object data="c.pdf"></object>"#;
    assert_eq!(
        ok(&["-B", "-a", "data", "object"], detected),
        "https://e.com/b/c.pdf\n"
    );
}

#[test]
fn base_rewrites_the_attribute_that_counts() {
    // With a repeated attribute the first one wins, as in `NodeRef::attr`.
    assert_eq!(
        ok(
            &["-b", "https://x.dev/d/", "-a", "href", "a"],
            "<a href=a href=b>x</a>"
        ),
        "https://x.dev/d/a\n"
    );
}

#[test]
fn base_covers_every_url_attribute() {
    // The library's one list of URL attributes, beyond href/src/srcset.
    let html = r#"<link rel=preload as=image imagesrcset="a.png 1x, b.png 2x"><svg><use xlink:href="s.svg#i"></use><image href="i.png"></image></svg><a href="x" ping="/p1 p2">x</a><table background="bg.png"><tr><td style="background:url(d.png)" data-src="lazy.png">c</td></tr></table><meta http-equiv=refresh content="0; url=next.html">"#;
    assert_eq!(
        ok(&["-b", "https://e.com/d/"], html),
        r#"<link rel="preload" as="image" imagesrcset="https://e.com/d/a.png 1x, https://e.com/d/b.png 2x"><svg><use xlink:href="https://e.com/d/s.svg#i"></use><image href="https://e.com/d/i.png"></image></svg><a href="https://e.com/d/x" ping="https://e.com/p1 https://e.com/d/p2">x</a><table background="https://e.com/d/bg.png"><tr><td style="background:url(https://e.com/d/d.png)" data-src="https://e.com/d/lazy.png">c</td></tr></table><meta http-equiv="refresh" content="0; url=https://e.com/d/next.html">
"#
    );
    // `-B` reads the same list.
    let detected = r#"<base href="https://e.com/b/"><td background="bg.png"></td>"#;
    assert_eq!(
        ok(&["-B", "-a", "background", "td"], detected),
        "https://e.com/b/bg.png\n"
    );
}

#[test]
fn strip_tracking_cleans_every_url() {
    let html = r#"<a href="/x?id=1&amp;utm_source=a&amp;GCLID=2#t">a</a><img srcset="i.png?fbclid=1 1x, j.png 2x"><form action="/f?utm_medium=m"></form>"#;
    assert_eq!(
        ok(&["--strip-tracking"], html),
        "<a href=\"/x?id=1#t\">a</a><img srcset=\"i.png 1x, j.png 2x\"><form action=\"/f\"></form>\n"
    );
    // After `-b`, and before the output: --links, -a, Markdown.
    assert_eq!(
        ok(
            &["--strip-tracking", "-b", "https://e.com/", "--links"],
            html
        ),
        "https://e.com/x?id=1#t\ta\n"
    );
    assert_eq!(ok(&["--strip-tracking", "-m"], html), "[a](/x?id=1#t)\n");
    // Without the flag, URLs are kept as written.
    assert!(ok(&["-a", "href", "a"], html).contains("utm_source=a"));
}

#[test]
fn base_url_must_be_absolute() {
    for bad in ["/relative/", "not a url", "htps://", "https://"] {
        let (out, err, code) = domq(&["-b", bad, "-a", "href", "a"], "<a href=\"b\">B</a>");
        assert_eq!(code, 2, "exit code for -b {bad}");
        assert!(out.is_empty(), "stdout for -b {bad}: {out:?}");
        assert!(
            err.contains("--base must be an absolute URL (scheme://…)")
                && err.contains("domq --help"),
            "stderr for -b {bad}: {err}"
        );

        let (out, err, code) = domq(
            &[&format!("--base={bad}"), "-a", "href", "a"],
            "<a href=\"b\">B</a>",
        );
        assert_eq!(code, 2, "exit code for --base={bad}");
        assert!(out.is_empty(), "stdout for --base={bad}: {out:?}");
        assert!(
            err.contains("--base must be an absolute URL (scheme://…)")
                && err.contains("domq --help"),
            "stderr for --base={bad}: {err}"
        );
    }
}

#[test]
fn remove_nodes_before_selecting() {
    assert_eq!(
        ok(&["-r", "nav", "-r", "footer", "-a", "href", "a"], PAGE),
        "post-1.html\n"
    );
}

#[test]
fn text_output() {
    assert_eq!(ok(&["-t", "h1"], PAGE), "Hello & welcome\n");
}

#[test]
fn markdown_output() {
    let md = ok(&["--markdown", "article"], PAGE);
    assert!(md.starts_with("# Hello & welcome\n"), "{md}");
    assert!(md.contains("[post](post-1.html)"), "{md}");
}

#[test]
fn markdown_options_cli_flags() {
    let html = "<article><p>See <a href='https://example.com' title='Home'>Example</a> and <img src='logo.png' alt='Logo'>.</p></article>";

    // --markdown-links reference
    let md_ref = ok(&["-m", "--markdown-links", "reference"], html);
    assert!(md_ref.contains("[Example][1]"));
    assert!(md_ref.contains("[1]: https://example.com \"Home\""));

    // --markdown-links footer
    let md_footer = ok(&["-m", "--markdown-links", "footer"], html);
    assert!(md_footer.contains("Example [1]"));
    assert!(md_footer.contains("### Links\n\n1. [Example](https://example.com \"Home\")"));

    // --markdown-images alt
    let md_alt = ok(&["-m", "--markdown-images", "alt"], html);
    assert!(md_alt.contains("Logo"));
    assert!(!md_alt.contains("![Logo]"));

    // --markdown-images drop
    let md_drop = ok(&["-m", "--markdown-images", "drop"], html);
    assert!(!md_drop.contains("Logo"));
    assert!(!md_drop.contains("logo.png"));

    // --markdown-drop-data-uris
    let data_html = "<p><img src='data:image/png;base64,abc' alt='Dot'> <a href='data:text/plain,hi'>link</a></p>";
    let md_data = ok(&["-m", "--markdown-drop-data-uris"], data_html);
    assert_eq!(md_data, "Dot link\n");
}

#[test]
fn markdown_options_reject_other_modes_in_either_order() {
    let options: &[&[&str]] = &[
        &["--markdown-links", "reference"],
        &["--markdown-images", "drop"],
        &["--markdown-drop-data-uris"],
        &["--markdown-headings", "setext"],
        &["--markdown-bullet", "star"],
        &["--markdown-emphasis", "_"],
        &["--markdown-fence", "tilde"],
        &["--markdown-keep", "sup"],
        &["--markdown-skip", "nav"],
        &["--frontmatter"],
        &["--llm"],
    ];
    for option in options {
        for (mode, name) in [
            ("-t", "--text"),
            ("-j", "--json"),
            ("--jsonl", "--jsonl"),
            ("--csv", "--csv"),
            ("-c", "--count"),
        ] {
            let mut before = option.to_vec();
            before.extend([mode, "article"]);
            let mut after = vec![mode];
            after.extend_from_slice(option);
            after.push("article");

            let expected = format!("{} needs -m/--markdown (got {name})", option[0]);
            for args in [before, after] {
                let (out, err, code) = domq(&args, PAGE);
                assert_eq!(code, 2, "{args:?}: {err}");
                assert!(out.is_empty(), "{args:?}: {out}");
                assert!(err.contains(&expected), "{args:?}: {err}");
            }
        }
    }
}

#[test]
fn markdown_options_still_imply_markdown() {
    let options: &[&[&str]] = &[
        &["--markdown-links", "reference"],
        &["--markdown-images", "drop"],
        &["--markdown-drop-data-uris"],
        &["--markdown-headings", "setext"],
        &["--markdown-bullet", "star"],
        &["--markdown-emphasis", "_"],
        &["--markdown-fence", "tilde"],
        &["--markdown-keep", "sup"],
        &["--markdown-skip", "nav"],
        &["--frontmatter"],
        &["--llm"],
    ];
    for option in options {
        let implied = ok(option, PAGE);
        let mut explicit = option.to_vec();
        explicit.push("-m");
        assert_eq!(implied, ok(&explicit, PAGE), "{option:?}");
        assert_ne!(implied, ok(&[], PAGE), "{option:?}");
    }
}

#[test]
fn text_layout_flags() {
    let html = "<p>one two three four five six</p>\
                <table><tr><th>Name<th>Qty<tr><td>Apples<td>3</table>";
    assert_eq!(
        ok(&["-t", "--wrap", "10"], html),
        "one two\nthree four\nfive six\n\nName\tQty\nApples\t3\n"
    );
    assert_eq!(
        ok(&["--align-tables", "-t"], html),
        "one two three four five six\n\nName    Qty\nApples  3\n"
    );
    // They imply -t, apply to each match, and --wrap 0 does not wrap.
    assert_eq!(
        ok(&["--wrap", "7", "--align-tables", "p, table"], html),
        "one two\nthree\nfour\nfive\nsix\nName    Qty\nApples  3\n"
    );
    assert_eq!(ok(&["--wrap", "0"], html), ok(&["-t"], html));
    for (args, expected) in [
        (
            &["--wrap", "-1"][..],
            "--wrap must be a whole number of columns, not '-1'",
        ),
        (
            &["-j", "--wrap", "9"],
            "--wrap needs -t/--text or -m/--markdown (got --json)",
        ),
        (
            &["--align-tables", "-j"],
            "--align-tables needs -t/--text (got --json)",
        ),
        (
            &["--links", "--align-tables"],
            "--align-tables cannot be combined with --links",
        ),
        (
            &["-a", "href", "--wrap", "9"],
            "--wrap cannot be combined with --attribute",
        ),
    ] {
        let err = usage_error(args, html);
        assert!(err.contains(expected), "{args:?}: {err}");
    }
}

#[test]
fn markdown_style_flags() {
    let html = "<nav>Menu</nav><h1>Title</h1><p><em>One</em> two three four five, x<sup>2</sup></p>\
                <ul><li>a<li>b</ul><pre><code>code</code></pre>";
    assert_eq!(
        ok(
            &[
                "--markdown-headings",
                "setext",
                "--markdown-bullet",
                "+",
                "--markdown-emphasis",
                "underscore",
                "--markdown-fence",
                "~",
                "--markdown-skip",
                "nav",
                "--markdown-keep",
                "SUP,kbd",
                "--wrap",
                "16",
            ],
            html,
        ),
        "Title\n=====\n\n_One_ two three\nfour five, x<sup>2</sup>\n\n+ a\n+ b\n\n~~~\ncode\n~~~\n"
    );
    // Repeated lists add up; --wrap shapes the chunks' Markdown too.
    let chunks = ok(
        &[
            "--chunks",
            "--markdown-skip",
            "nav",
            "--markdown-skip",
            "pre,ul",
            "--wrap",
            "16",
        ],
        html,
    );
    assert!(
        chunks.contains(r##""markdown":"# Title\n\n*One* two three\nfour five, x2""##),
        "{chunks}"
    );
    for (args, expected) in [
        (
            &["--markdown-bullet", "x"][..],
            "invalid --markdown-bullet: \"x\" (expected dash, star, plus)",
        ),
        (
            &["--markdown-headings", "h1"],
            "invalid --markdown-headings: \"h1\" (expected atx or setext)",
        ),
        (
            &["--chunks", "--markdown-headings", "setext"],
            "--markdown-headings cannot be combined with --chunks",
        ),
        (
            &["--chunks", "--markdown-fence", "tilde"],
            "--markdown-fence cannot be combined with --chunks",
        ),
    ] {
        let err = usage_error(args, html);
        assert!(err.contains(expected), "{args:?}: {err}");
    }
}

#[test]
fn frontmatter_output() {
    let page = r#"<html lang="en"><head><title>Notes: "fast" #1</title>
        <meta name="author" content="Ada"><link rel="canonical" href="/p/1">
        <meta property="og:image" content="cover.png"></head>
        <body><nav><a href="/">Home</a></nav>
        <article><h1>Arena trees</h1><p>One vector holds <a href="nodes">every node</a>.</p>
        <p>Indexes link them.</p></article></body></html>"#;
    let head = "---\n\
        title: \"Notes: \\\"fast\\\" #1\"\n\
        canonical: \"/p/1\"\n\
        author: \"Ada\"\n\
        lang: \"en\"\n\
        image: \"cover.png\"\n";
    assert_eq!(
        ok(&["--frontmatter"], page),
        format!(
            "{head}word_count: 11\n---\n\n[Home](/)\n\n# Arena trees\n\n\
             One vector holds [every node](nodes).\n\nIndexes link them.\n"
        )
    );
    // The metadata is the page's, read before --main narrows it; --base
    // resolves its URLs as it does the links.
    let md = ok(
        &["--main", "--frontmatter", "-b", "https://ex.com/a/"],
        page,
    );
    assert!(
        md.starts_with(
            "---\ntitle: \"Notes: \\\"fast\\\" #1\"\ncanonical: \"https://ex.com/p/1\"\n"
        ),
        "{md}"
    );
    assert!(
        md.contains("image: \"https://ex.com/a/cover.png\"\n"),
        "{md}"
    );
    assert!(
        md.ends_with("word_count: 10\n---\n\n# Arena trees\n\nOne vector holds [every node](https://ex.com/a/nodes).\n\nIndexes link them.\n"),
        "{md}"
    );
    // One frontmatter for all the matches, counting their words.
    assert_eq!(
        ok(&["--frontmatter", "p"], page),
        format!(
            "{head}word_count: 8\n---\n\n\
             One vector holds [every node](nodes).\n\nIndexes link them.\n"
        )
    );
    // Nothing matches: the frontmatter alone, and no match for --exit-status.
    let (out, _, code) = domq(&["--frontmatter", "--exit-status", "table"], page);
    assert_eq!(code, 1);
    assert_eq!(out, format!("{head}word_count: 0\n---\n"));
}

#[test]
fn llm_output() {
    let page = r##"<article><h2 id="a">Intro<a href="#a">¶</a></h2>
        <p>See <a href="https://ex.com/p?id=2&amp;utm_source=rss">the post</a>,
        <a href="#b">below</a> and <a href="https://ex.com/">https://ex.com/</a>.
        <img src="chart.png" alt="A chart"><a href="/feed"></a>
        <img src="data:image/png;base64,AAAA" alt="a dot"></p></article>"##;
    assert_eq!(
        ok(&["--llm"], page),
        "## Intro\n\nSee [the post](https://ex.com/p?id=2), below and https://ex.com/. \
         A chart a dot\n"
    );
    // Explicit Markdown flags apply on top of the preset.
    assert_eq!(
        ok(
            &[
                "--llm",
                "--markdown-images",
                "keep",
                "--markdown-links",
                "footer"
            ],
            page
        ),
        "## Intro\n\nSee the post [1], below and https://ex.com/. ![A chart](chart.png) \
         a dot\n\n### Links\n\n1. [the post](https://ex.com/p?id=2)\n"
    );
    // --base resolves the in-page links first; they are still in-page.
    assert_eq!(
        ok(&["--llm", "-b", "https://ex.com/doc", "p"], page),
        "See [the post](https://ex.com/p?id=2), below and https://ex.com/. A chart a dot\n"
    );
}

#[test]
fn tokens_estimate_the_output() {
    let estimate = |out: &str| format!("{}\n", domq::estimated_tokens(out.trim_end_matches('\n')));
    for mode in [
        &[][..],
        &["-m"],
        &["-t"],
        &["-j"],
        &["--llm"],
        &["--meta"],
        &["--links"],
    ] {
        let out = ok(mode, PAGE);
        let mut args = mode.to_vec();
        args.push("--tokens");
        assert_eq!(ok(&args, PAGE), estimate(&out), "{mode:?}");
    }
    assert_eq!(ok(&["--tokens", "-t"], "<p>Hello, world!</p>"), "4\n");
    assert_eq!(ok(&["--tokens"], ""), "0\n");
    // Nothing matched is still nothing matched.
    let (out, _, code) = domq(&["--tokens", "--exit-status", "video"], PAGE);
    assert_eq!((out.as_str(), code), ("0\n", 1));
    let (_, err, code) = domq(&["--tokens", "-c"], PAGE);
    assert_eq!(code, 2);
    assert!(
        err.contains("--tokens and --count cannot be combined"),
        "{err}"
    );
}

#[test]
fn count_and_first() {
    assert_eq!(ok(&["-c", "a"], PAGE), "3\n");
    assert_eq!(ok(&["-1", "-t", "li"], PAGE), "one\n");
}

#[test]
fn first_applies_after_attribute_and_whitespace_filtering() {
    let html = "<a name=top>x</a><a href=/a>y</a><a href=/b>z</a>";
    assert_eq!(ok(&["-1", "-a", "href", "a"], html), "/a\n");

    let p = "<p>   </p><p>x</p><p>y</p>";
    assert_eq!(ok(&["-1", "-w", "-t", "p"], p), "x\n");
    assert_eq!(ok(&["-1", "-w", "-m", "p"], p), "x\n");

    assert_eq!(ok(&["-w", "-c", "p"], p), "2\n");
    assert_eq!(ok(&["-c", "p"], p), "3\n");
    assert_eq!(ok(&["-1", "-w", "-c", "p"], p), "1\n");

    let blank = "<p> </p><p>\t\n</p>";
    assert_eq!(ok(&["-w", "-c", "p"], blank), "0\n");
    assert_eq!(domq(&["--exit-status", "-w", "-c", "p"], blank).2, 1);
    assert_eq!(domq(&["--exit-status", "-1", "-w", "-t", "p"], blank).2, 1);
    assert_eq!(domq(&["--exit-status", "-1", "-w", "-t", "p"], p).2, 0);
}

#[test]
fn json_output() {
    assert_eq!(
        ok(&["-j", "li"], PAGE),
        concat!(
            r#"[{"type":"element","tag":"li","attrs":{},"children":[{"type":"text","value":"one"}]},"#,
            r#"{"type":"element","tag":"li","attrs":{},"children":[{"type":"text","value":"two"}]}]"#,
            "\n"
        )
    );
    assert_eq!(ok(&["-j", "-a", "href", "nav a"], PAGE), "[\"/\"]\n");
}

#[test]
fn no_selector_uses_whole_document() {
    assert_eq!(ok(&[], "<p>a<p>b"), "<p>a</p><p>b</p>\n");
    assert_eq!(ok(&["-t"], "<p>a<p>b"), "a\n\nb\n");
}

#[test]
fn pretty_output() {
    assert_eq!(
        ok(&["-p", "ul"], PAGE),
        "<ul>\n  <li>one</li>\n  <li>two</li>\n</ul>\n"
    );
    // Empty values keep their `=""`, as in `to_html` (#38).
    assert_eq!(
        ok(&["-p"], "<input value='' disabled>"),
        "<input value=\"\" disabled=\"\">\n"
    );
}

#[test]
fn pretty_breaks_lines_only_around_blocks() {
    assert_eq!(
        ok(
            &["-p"],
            "<div><p>Hello <b>world</b>!</p><ul><li>a<li><i>b</i> c</ul><span>x</span><span>y</span></div>"
        ),
        "<div>\n  <p>Hello <b>world</b>!</p>\n  <ul>\n    <li>a</li>\n    <li><i>b</i> c</li>\n  </ul>\n  \
         <span>x</span><span>y</span>\n</div>\n"
    );
}

/// `-p` adds or drops whitespace only where it cannot change the text (#153).
#[test]
fn pretty_keeps_the_text() {
    let mut pages = vec![
        (
            "inline".to_string(),
            "<div><span>a</span><span>b</span></div>".to_string(),
        ),
        (
            "long".to_string(),
            "<p>Hello <b>world</b>, this is a sentence that is long enough to exceed \
             the eighty character inline limit<i>!</i></p>"
                .to_string(),
        ),
    ];
    // The sample pages (skipped outside the repository).
    let samples = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/pages"));
    let in_repo = samples.is_dir();
    let mut dirs = vec![samples];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "html") {
                let html = std::fs::read_to_string(&path).expect("read page");
                pages.push((path.display().to_string(), html));
            }
        }
    }
    assert!(!in_repo || pages.len() > 2, "no sample pages found");
    for (name, html) in &pages {
        let pretty = ok(&["-p"], html);
        assert_eq!(ok(&["-t"], &pretty), ok(&["-t"], html), "{name}:\n{pretty}");
        // Pretty-printing its own output changes nothing.
        assert_eq!(ok(&["-p"], &pretty), pretty, "{name}");
    }
}

#[test]
fn no_match_is_empty_success() {
    assert_eq!(ok(&["table"], PAGE), "");
}

#[test]
fn invalid_selector_points_at_problem() {
    let (out, err, code) = domq(&["a:hover"], PAGE);
    assert_eq!(code, 1);
    assert_eq!(out, "");
    assert!(err.contains("invalid selector"), "{err}");
    assert!(err.contains("a:hover"), "{err}");
}

#[test]
fn invalid_selector_hints_at_other_tools_habits() {
    let (out, err, code) = domq(&["li:first"], PAGE);
    assert_eq!((out.as_str(), code), ("", 1));
    assert_eq!(
        err,
        "domq: invalid selector: unsupported pseudo-class ':first'\n  li:first\n    ^\n\
         hint: ':first' is jQuery, not CSS: use :first-of-type (or :first-child), or -1 for the first match\n"
    );
    for (args, hint) in [
        (
            &["a::attr(href)"][..],
            "hint: '::attr(href)' is Scrapy (parsel), not CSS: drop it and add -a href (--attribute href)\n",
        ),
        (
            &["-e", "t=h1::text"],
            "hint: '::text' is Scrapy (parsel), not CSS: drop it: a field's value is the text of its match\n",
        ),
        (
            &["-e", "u=a::attr(href)"],
            "hint: '::attr(href)' is Scrapy (parsel), not CSS: write a@href\n",
        ),
        (
            &["-r", "nav:first", "-t"],
            "hint: ':first' is jQuery, not CSS: use :first-of-type (or :first-child)\n",
        ),
        (&["//article/h1"], "hint: this looks like XPath"),
    ] {
        let (_, err, code) = domq(args, PAGE);
        assert_eq!(code, 1, "{args:?}");
        assert!(
            err.contains("^\nhint: ") && err.contains(hint),
            "{args:?}: {err}"
        );
    }
    // Other errors keep the bare message.
    let (_, err, _) = domq(&["a:hover"], PAGE);
    assert!(!err.contains("hint"), "{err}");
}

#[test]
fn usage_errors_exit_2() {
    let (_, err, code) = domq(&["--bogus"], "");
    assert_eq!(code, 2);
    assert!(err.contains("--bogus"), "{err}");
}

#[test]
fn unknown_options_suggest_the_closest() {
    for (args, message) in [
        (
            &["--mardown"][..],
            "domq: unknown option '--mardown' (did you mean '--markdown'?)\n\
             Try 'domq --help' for more information.\n",
        ),
        (
            &["-text", "h1"],
            "domq: unknown option '-text' (did you mean '--text'?)\n\
             Try 'domq --help' for more information.\n",
        ),
        (
            &["lint", "--quite"],
            "domq: unknown lint option '--quite' (did you mean '--quiet'?)\n\
             Try 'domq lint --help' for more information.\n",
        ),
    ] {
        assert_eq!(usage_error(args, PAGE), message, "{args:?}");
    }
}

#[test]
fn output_formats_do_not_combine() {
    for (args, message) in [
        (&["-t", "-j"][..], "--text and --json cannot be combined"),
        (&["-c", "--csv"], "--count and --csv cannot be combined"),
        (
            &["--jsonl", "-m"],
            "--jsonl and --markdown cannot be combined",
        ),
        (&["-tc", "p"], "--text and --count cannot be combined"),
        (
            &["--links", "-j", "--jsonl"],
            "--json and --jsonl cannot be combined",
        ),
        (&["--meta", "-c"], "--meta cannot be combined with --count"),
        (
            &["-e", "a=h1", "--csv"],
            "--extract cannot be combined with --csv",
        ),
        (
            &["-m", "-a", "href"],
            "--markdown cannot be combined with --attribute",
        ),
    ] {
        let err = usage_error(args, PAGE);
        assert!(err.contains(message), "{args:?}: {err}");
    }
    // The same flag twice is fine, and so are the modifiers.
    assert_eq!(ok(&["-t", "--text", "h1"], PAGE), "Hello & welcome\n");
    assert_eq!(ok(&["-c", "-a", "href", "a"], PAGE), "3\n");
    assert_eq!(ok(&["-c", "-1", "li"], PAGE), "1\n");
}

#[test]
fn reads_file_and_writes_output() {
    let dir = std::env::temp_dir().join(format!("domq-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let input = dir.join("in.html");
    let output = dir.join("out.txt");
    std::fs::write(&input, PAGE).expect("write input");
    ok(
        &[
            "-f",
            input.to_str().expect("path"),
            "-o",
            output.to_str().expect("path"),
            "-t",
            "h1",
        ],
        "",
    );
    assert_eq!(
        std::fs::read_to_string(&output).expect("read output"),
        "Hello & welcome\n"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn several_files_are_told_apart() {
    let dir = scratch("several");
    let path = |name: &str| dir.join(name).to_str().expect("path").to_string();
    let (a, b) = (path("a.html"), path("b.html"));
    std::fs::write(
        &a,
        "<h1>A</h1><p><a href=/x>x</a></p><table><tr><td>a,1<td>\"q\"</table>",
    )
    .expect("write");
    std::fs::write(&b, "<h1>B</h1><table><tr><td>b</table>").expect("write");
    let run = |args: &[&str]| {
        let mut all: Vec<&str> = args.to_vec();
        all.extend(["-f", &a, "-f", &b]);
        ok(&all, "")
    };
    // Lines start with FILE:, as in grep.
    assert_eq!(run(&["-t", "h1"]), format!("{a}:A\n{b}:B\n"));
    assert_eq!(run(&["h1"]), format!("{a}:<h1>A</h1>\n{b}:<h1>B</h1>\n"));
    assert_eq!(run(&["-c", "a"]), format!("{a}:1\n{b}:0\n"));
    assert_eq!(run(&["-a", "href", "a"]), format!("{a}:/x\n"));
    assert_eq!(run(&["--links"]), format!("{a}:/x\tx\n"));
    assert_eq!(run(&["-1", "-t", "h1, a"]), format!("{a}:A\n{b}:B\n"));
    // JSON Lines get a "file" field; JSON an array of {"file", "matches"}.
    assert_eq!(
        run(&["-e", "t=h1"]),
        format!(
            "{{\"file\":{},\"t\":\"A\"}}\n{{\"file\":{},\"t\":\"B\"}}\n",
            json(&a),
            json(&b)
        )
    );
    assert_eq!(
        run(&["-a", "href", "--jsonl", "a"]),
        format!("{{\"file\":{},\"value\":\"/x\"}}\n", json(&a))
    );
    assert_eq!(
        run(&["--jsonl", "-e", "file=h1"]),
        format!(
            "{{\"file\":{},\"value\":{{\"file\":\"A\"}}}}\n{{\"file\":{},\"value\":{{\"file\":\"B\"}}}}\n",
            json(&a),
            json(&b)
        )
    );
    assert_eq!(
        run(&["-a", "href", "-j", "a"]),
        format!(
            "[{{\"file\":{},\"matches\":[\"/x\"]}},{{\"file\":{},\"matches\":[]}}]\n",
            json(&a),
            json(&b)
        )
    );
    assert!(run(&["--meta"]).starts_with(&format!("{{\"file\":{},\"title\":", json(&a))));
    // CSV gets a first column.
    let csv_field = |s: &str| {
        domq::to_csv([[s]])
            .trim_end_matches(['\r', '\n'])
            .to_string()
    };
    assert_eq!(
        run(&["--csv"]),
        format!(
            "{},\"a,1\",\"\"\"q\"\"\"\r\n\r\n{},b\r\n",
            csv_field(&a),
            csv_field(&b)
        )
    );
    // --no-filename: each output as is, one after another.
    assert_eq!(run(&["--no-filename", "-t", "h1"]), "A\nB\n");
    assert_eq!(run(&["--no-filename", "-c", "a"]), "1\n0\n");
    assert_eq!(run(&["--no-filename", "-m", "h1"]), "# A\n\n# B\n");
    assert_eq!(
        run(&["--no-filename", "--csv"]),
        "\"a,1\",\"\"\"q\"\"\"\r\n\r\nb\r\n"
    );
    // --exit-status looks at every file.
    let (_, _, code) = domq(&["--exit-status", "a", "-f", &a, "-f", &b], "");
    assert_eq!(code, 0);
    let (out, _, code) = domq(&["--exit-status", "-c", "img", "-f", &a, "-f", &b], "");
    assert_eq!((out, code), (format!("{a}:0\n{b}:0\n"), 1));
    // An unreadable file is reported and skipped; the run fails.
    let missing = path("missing.html");
    let (out, err, code) = domq(&["-t", "h1", "-f", &a, "-f", &missing, "-f", &b], "");
    assert_eq!((out, code), (format!("{a}:A\n{b}:B\n"), 1));
    assert!(
        err.starts_with(&format!("domq: reading {missing}: ")),
        "{err}"
    );
    // -o writes one combined output; stdin is "<stdin>".
    let output = path("out.txt");
    let (_, err, code) = domq(
        &["-t", "h1", "-f", "-", "-f", &b, "-o", &output],
        "<h1>S</h1>",
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        std::fs::read_to_string(&output).expect("read"),
        format!("<stdin>:S\n{b}:B\n")
    );
    // One -f is exactly stdin.
    for args in [
        &["h1"][..],
        &["-t"],
        &["-j"],
        &["--jsonl", "h1"],
        &["--csv"],
        &["-e", "t=h1"],
        &["--meta"],
        &["-c", "a"],
    ] {
        let mut with_file = args.to_vec();
        with_file.extend(["-f", &a]);
        let html = std::fs::read_to_string(&a).expect("read");
        assert_eq!(ok(&with_file, ""), ok(args, &html), "{args:?}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// `s` as a JSON string.
fn json(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn usage_error(args: &[&str], stdin: &str) -> String {
    let (out, err, code) = domq(args, stdin);
    assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
    err
}

// --- --extract ---------------------------------------------------------------

#[test]
fn extract_one_object() {
    assert_eq!(
        ok(
            &[
                "-e",
                "title=h1",
                "-e",
                "first=li",
                "-e",
                "items=li[]",
                "-e",
                "img=img@src",
                "-e",
                "missing=table",
                "-e",
                "none=table[]",
            ],
            PAGE
        ),
        concat!(
            r#"{"title":"Hello & welcome","first":"one","items":["one","two"],"#,
            r#""img":"img/a.png","missing":null,"none":[]}"#,
            "\n"
        )
    );
}

#[test]
fn extract_resolves_url_attributes_with_base() {
    assert_eq!(
        ok(
            &["-B", "-e", "post=article a@href", "-e", "img=img@src"],
            PAGE
        ),
        concat!(
            r#"{"post":"https://example.com/blog/post-1.html","#,
            r#""img":"https://example.com/blog/img/a.png"}"#,
            "\n"
        )
    );
}

const CARDS: &str = r#"
<div class=card data-id=1><h2>Ann</h2><a href=/a>Profile</a>
  <span class=tag>rust</span> <span class=tag>wasm</span></div>
<div class=card data-id=2><h2> Bob </h2><span class=tag> </span></div>"#;

#[test]
fn extract_per_scope_match() {
    let args = [
        ".card",
        "-e",
        "name=h2",
        "-e",
        "url=a@href",
        "-e",
        "id=@data-id",
        "-e",
        "tags=.tag[]",
    ];
    assert_eq!(
        ok(&args, CARDS),
        concat!(
            r#"[{"name":"Ann","url":"/a","id":"1","tags":["rust","wasm"]},"#,
            r#"{"name":"Bob","url":null,"id":"2","tags":[""]}]"#,
            "\n"
        )
    );
    assert_eq!(
        ok(&[&args[..], &["--jsonl"]].concat(), CARDS),
        concat!(
            r#"{"name":"Ann","url":"/a","id":"1","tags":["rust","wasm"]}"#,
            "\n",
            r#"{"name":"Bob","url":null,"id":"2","tags":[""]}"#,
            "\n"
        )
    );
    // `-1`: the first scope only; `-w`: blank values are skipped.
    assert_eq!(
        ok(&[".card", "-1", "-e", "id=@data-id"], CARDS),
        "[{\"id\":\"1\"}]\n"
    );
    assert_eq!(
        ok(&[".card:last-child", "-w", "-e", "tags=.tag[]"], CARDS),
        "[{\"tags\":[]}]\n"
    );
}

#[test]
fn extract_nested_scopes() {
    // Each scope searches its own subtree, nested scopes included.
    let html = "<div id=1><span>a</span><div id=2><span id=s> </span>\
                <div id=3><span>c</span></div></div></div>";
    assert_eq!(
        ok(
            &["div", "-e", "id=@id", "-e", "s=span", "-e", "all=span[]"],
            html
        ),
        concat!(
            r#"[{"id":"1","s":"a","all":["a","","c"]},"#,
            r#"{"id":"2","s":"","all":["","c"]},"#,
            r#"{"id":"3","s":"c","all":["c"]}]"#,
            "\n"
        )
    );
    assert_eq!(
        ok(&["div", "-w", "-e", "s=span", "-e", "id=span@id"], html),
        concat!(
            r#"[{"s":"a","id":"s"},{"s":"c","id":"s"},{"s":"c","id":null}]"#,
            "\n"
        )
    );
    assert_eq!(
        ok(
            &["div", "-e", "id=span@id", "-e", "kids=:scope > span[]"],
            html
        ),
        concat!(
            r#"[{"id":"s","kids":["a"]},{"id":"s","kids":[""]},"#,
            r#"{"id":null,"kids":["c"]}]"#,
            "\n"
        )
    );
}

#[test]
fn extract_scope_without_matches() {
    assert_eq!(ok(&["table", "-e", "x=td"], PAGE), "[]\n");
    assert_eq!(ok(&["table", "-e", "x=td", "--jsonl"], PAGE), "");
}

#[test]
fn extract_attribute_skips_matches_without_it() {
    assert_eq!(
        ok(&["-e", "src=img@src"], "<img alt=x><img src=b.png>"),
        "{\"src\":\"b.png\"}\n"
    );
}

#[test]
fn extract_spec_escaping() {
    let html = r#"<a href="mailto:me@x.org" title="a@b">mail</a><i class="w@sm">i</i>"#;
    assert_eq!(
        ok(
            &[
                "-e",
                r#"mail=a[href^="mailto:me@x"]@href"#,
                "-e",
                r#"text=[title="a@b"]"#,
                "-e",
                r"i=.w\@sm",
            ],
            html
        ),
        "{\"mail\":\"mailto:me@x.org\",\"text\":\"mail\",\"i\":\"i\"}\n"
    );
}

#[test]
fn extract_errors() {
    assert!(usage_error(&["-e", "title"], PAGE).contains("NAME=SELECTOR"));
    assert!(usage_error(&["-e", "a=h1", "-e", "a=h2"], PAGE).contains("twice"));
    assert!(usage_error(&["-e", "a=h1", "--links"], PAGE).contains("--links"));
    assert!(usage_error(&["-e", "a=h1", "-t"], PAGE).contains("--text"));
    let (out, err, code) = domq(&["-e", "x=a:hover"], PAGE);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("--extract x: invalid selector"), "{err}");
}

// --- --jsonl -----------------------------------------------------------------

#[test]
fn jsonl_output() {
    assert_eq!(
        ok(&["--jsonl", "li"], PAGE),
        concat!(
            r#"{"type":"element","tag":"li","attrs":{},"children":[{"type":"text","value":"one"}]}"#,
            "\n",
            r#"{"type":"element","tag":"li","attrs":{},"children":[{"type":"text","value":"two"}]}"#,
            "\n"
        )
    );
    assert_eq!(
        ok(&["--jsonl", "-a", "href", "a"], PAGE),
        "\"/\"\n\"post-1.html\"\n\"https://other.dev/x\"\n"
    );
    assert_eq!(ok(&["--jsonl"], "<b>x</b>").lines().count(), 1);
    assert_eq!(ok(&["--jsonl", "table"], PAGE), "");
}

// --- --csv -------------------------------------------------------------------

const TABLES: &str = r#"
<table id=a><thead><tr><th>Name<th>Note</thead>
  <tr><td>Ann<td>says "hi", twice
  <tr><td colspan=2>merged</table>
<p>between</p>
<table id=empty></table>
<table id=b><tr><td>1<td>2</table>"#;

#[test]
fn csv_output() {
    let first = "Name,Note\r\nAnn,\"says \"\"hi\"\", twice\"\r\nmerged,merged\r\n";
    assert_eq!(ok(&["--csv"], TABLES), format!("{first}\r\n1,2\r\n"));
    assert_eq!(ok(&["--csv", "-1"], TABLES), first);
    assert_eq!(ok(&["--csv", "#b"], TABLES), "1,2\r\n");
    // Non-table matches and tables without rows are skipped.
    assert_eq!(ok(&["--csv", "p, #empty"], TABLES), "");
    assert_eq!(ok(&["--csv"], PAGE), "");
    assert!(usage_error(&["--csv", "-a", "href"], TABLES).contains("--csv"));

    let single_empty_cell =
        "<table><tr><td>a</td></tr><tr><td></td></tr><tr><td>b</td></tr></table>";
    assert_eq!(ok(&["--csv"], single_empty_cell), "a\r\n\"\"\r\nb\r\n");

    let wrapped = "<div id=r><table><tr><td>1</td></tr></table></div>";
    assert_eq!(ok(&["--csv", "#r"], wrapped), "1\r\n");
}

// --- --main ------------------------------------------------------------------

const ARTICLE: &str = r#"<html><head><title>Arena trees</title></head><body>
<nav><a href="/">Home</a> <a href="/blog">Blog</a></nav>
<div class="post">
  <h1>Arena trees</h1>
  <p>An arena stores every node in one vector, and links them by index.</p>
  <p>Traversal is cheap, removal is a flag, and <a href="rc">nothing is reference-counted</a>.</p>
</div>
<div id="comments"><p>Great post, thanks for writing it up in so much detail!</p></div>
<footer><a href="/about">About</a></footer>
</body></html>"#;

#[test]
fn main_narrows_the_document() {
    assert_eq!(
        ok(&["--main", "--markdown"], ARTICLE),
        "# Arena trees\n\nAn arena stores every node in one vector, and links them by index.\n\n\
         Traversal is cheap, removal is a flag, and [nothing is reference-counted](rc).\n"
    );
    assert_eq!(ok(&["--main", "-c", "a"], ARTICLE), "1\n");
    assert_eq!(ok(&["--main", "-1", "-a", "class"], ARTICLE), "post\n");
    assert_eq!(
        ok(&["--main", "-e", "title=h1", "-e", "n=p[]"], ARTICLE),
        "{\"title\":\"Arena trees\",\"n\":[\"An arena stores every node in one vector, and links \
         them by index.\",\"Traversal is cheap, removal is a flag, and nothing is \
         reference-counted.\"]}\n"
    );
}

#[test]
fn main_is_the_whole_document() {
    // Selectors see the main element itself, and it is the output when
    // there is no selector.
    let (out, _, code) = domq(&["--main", "--exit-status", "-c", ".post"], ARTICLE);
    assert_eq!((out.as_str(), code), ("1\n", 0));
    let html = ok(&["--main"], ARTICLE);
    assert!(
        html.starts_with("<div class=\"post\">\n  <h1>") && html.ends_with("</p>\n</div>\n"),
        "{html}"
    );
    assert_eq!(domq(&["--main", "--exit-status"], ARTICLE).2, 0);
}

#[test]
fn main_keeps_input_positions() {
    // Not positions in a re-serialized copy of the main element.
    let link = r#"<a href="rc">nothing is reference-counted</a>"#;
    let at = ARTICLE.find(link).expect("link in ARTICLE");
    let range = format!("\"source_range\":[{},{}]", at, at + link.len());
    for args in [
        &["--main", "--outline", "--jsonl"][..],
        &["--main", "--outline", "-j", "p"],
        &["-r", "nav", "--main", "--outline", "-j"],
    ] {
        let out = ok(args, ARTICLE);
        assert!(out.contains(&range), "{args:?}: {out}");
    }
}

#[test]
fn main_keeps_a_document_that_is_the_content() {
    // Paragraphs at the top level: `main_content()` is `None`, but there is
    // something to read, so the whole document is kept.
    let html = "<h1>Arena trees</h1>\
        <p>An arena stores every node in one vector, and links them by index.</p>\
        <p>Traversal is cheap, removal is a flag, and nothing is reference-counted.</p>";
    let (out, _, code) = domq(&["--main", "--exit-status", "-t"], html);
    assert_eq!(code, 0);
    assert!(out.starts_with("Arena trees\n\nAn arena"), "{out}");
    assert!(out.contains("reference-counted"), "{out}");
    assert_eq!(ok(&["--main", "-c", "p"], html), "2\n");
}

#[test]
fn main_without_main_content_matches_nothing() {
    let nav = "<nav><a href=/>Home</a></nav>";
    let (out, err, code) = domq(&["--main", "--exit-status"], nav);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 1));
    let (out, err, code) = domq(&["--main"], nav);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
    for args in [
        &["-t"][..],
        &["-m"],
        &["a"],
        &["-a", "href"],
        &["--links"],
        &["--outline"],
        &["--csv"],
        &["--jsonl", "a"],
    ] {
        let (out, _, code) = domq(&[&["--main", "--exit-status"][..], args].concat(), nav);
        assert_eq!((out.as_str(), code), ("", 1), "{args:?}");
    }
    // Formats that always print a value print the empty one.
    let (out, _, code) = domq(&["--main", "--exit-status", "-c", "a"], nav);
    assert_eq!((out.as_str(), code), ("0\n", 1));
    let (out, _, code) = domq(&["--main", "--exit-status", "-j", "a"], nav);
    assert_eq!((out.as_str(), code), ("[]\n", 1));
    let (out, _, code) = domq(&["--main", "--exit-status", "-e", "x=a", "-e", "all="], nav);
    assert_eq!((out.as_str(), code), ("{\"x\":null,\"all\":\"\"}\n", 1));
}

#[test]
fn main_applies_after_base_and_remove() {
    assert_eq!(
        ok(&["--main", "-b", "https://x.dev/a/", "--links"], ARTICLE),
        "https://x.dev/a/rc\tnothing is reference-counted\n"
    );
    assert_eq!(ok(&["-r", "a", "--main", "-c", "a"], ARTICLE), "0\n");
}

// --- --article / --min-confidence --------------------------------------------

/// A blog post long enough for reader mode to be confident about it.
fn long_article() -> String {
    format!(
        r#"<html lang="en"><head><title>Arena trees | Field Notes</title>
        <meta property="og:site_name" content="Field Notes"></head><body>
        <nav><a href="/">Home</a> <a href="/blog">Blog</a></nav>
        <article><h1>Arena trees</h1><p class="byline">By Maya Lindqvist</p>{}</article>
        <footer><a href="/about">About</a></footer></body></html>"#,
        "<p>An arena stores every node in one vector, and links them by index, so the \
         whole tree is two allocations.</p>"
            .repeat(12)
    )
}

#[test]
fn article_prints_reader_mode_as_json() {
    let out = ok(&["--article"], &long_article());
    assert!(out.ends_with("}\n") && out.lines().count() == 1, "{out}");
    for field in [
        r#""title":"Arena trees""#,
        r#""byline":"Maya Lindqvist""#,
        r#""published":null"#,
        r#""lang":"en""#,
        r#""site_name":"Field Notes""#,
        r#""word_count":245,"reading_minutes":2"#,
        r#""readable":true"#,
        r#""reasons":["article-element"]"#,
        r##""markdown":"# Arena trees\n\nBy Maya Lindqvist\n\nAn arena"##,
    ] {
        assert!(out.contains(field), "{field} in {out}");
    }
    // Page-level: `--main` changes nothing; markdown options shape it.
    assert_eq!(ok(&["--article", "--main"], &long_article()), out);
    let html =
        "<article><p>See <a href=/docs>the docs</a> for more on arenas and trees.</p></article>";
    let reference = ok(
        &[
            "--article",
            "--markdown-links",
            "reference",
            "-b",
            "https://e.com/",
        ],
        html,
    );
    assert!(
        reference.contains(r#""markdown":"See [the docs][1] for more on arenas and trees.\n\n[1]: https://e.com/docs""#),
        "{reference}"
    );
    let inline = ok(&["--article", "-b", "https://e.com/"], html);
    assert!(
        inline.contains("[the docs](https://e.com/docs)"),
        "{inline}"
    );
}

#[test]
fn article_on_a_page_with_nothing_to_read() {
    let nav = "<nav><a href=/>Home</a></nav>";
    assert_eq!(
        domq(&["--article"], nav),
        ("null\n".into(), String::new(), 0)
    );
    assert_eq!(domq(&["--article", "--exit-status"], nav).2, 1);
    // Several files: one object per file, with its name.
    let dir = std::env::temp_dir().join(format!("domq-article-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.html"), dir.join("b.html"));
    std::fs::write(&a, long_article()).unwrap();
    std::fs::write(&b, nav).unwrap();
    let out = ok(
        &[
            "--article",
            "-f",
            a.to_str().unwrap(),
            "-f",
            b.to_str().unwrap(),
        ],
        "",
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].starts_with("{\"file\":") && lines[0].contains("\"title\":\"Arena trees\""));
    assert!(lines[1].ends_with(",\"value\":null}"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn min_confidence_fails_doubtful_pages() {
    // A listing: links and a cookie notice, not an article.
    let listing = format!(
        "<body><ul>{}</ul><p>We use cookies to improve your experience here.</p></body>",
        "<li><a href=/p>A product name</a> <a href=/c>Add to cart</a></li>".repeat(30)
    );
    let (out, err, code) = domq(&["--main", "-t", "--min-confidence", "0.5"], &listing);
    assert_eq!(code, 1);
    assert!(
        out.contains("Add to cart"),
        "the output is still printed: {out}"
    );
    assert!(
        err.starts_with("domq: <stdin>: reader mode's confidence 0.")
            && err.contains("is below --min-confidence 0.5"),
        "{err}"
    );
    let (_, _, code) = domq(&["--article", "--min-confidence", "0.5"], &listing);
    assert_eq!(code, 1);
    // A good article passes; so does a low bar.
    assert_eq!(
        domq(
            &["--main", "-t", "--min-confidence", "0.5"],
            &long_article()
        )
        .2,
        0
    );
    assert_eq!(
        domq(&["--main", "-t", "--min-confidence", "0"], &listing).2,
        0
    );
    // Nothing to read is a confidence of 0.
    let (_, err, code) = domq(
        &["--main", "--min-confidence", "0.1"],
        "<nav><a href=/>x</a></nav>",
    );
    assert_eq!(code, 1);
    assert!(err.contains("confidence 0.00"), "{err}");
}

#[test]
fn article_and_min_confidence_usage_errors() {
    for (args, message) in [
        (
            &["--min-confidence", "0.5"][..],
            "--min-confidence needs --main or --article",
        ),
        (
            &["--main", "--min-confidence", "2"],
            "--min-confidence must be a number from 0 to 1, not '2'",
        ),
        (
            &["--main", "--min-confidence", "x"],
            "--min-confidence must be a number from 0 to 1, not 'x'",
        ),
        (
            &["--article", "p"],
            "--article takes no SELECTOR (it reads the whole page)",
        ),
        (
            &["--article", "--meta"],
            "--meta and --article cannot be combined",
        ),
        (
            &["--article", "-t"],
            "--article cannot be combined with --text",
        ),
        (
            &["--article", "--frontmatter"],
            "--frontmatter cannot be combined with --article (its JSON has the metadata)",
        ),
    ] {
        let (out, err, code) = domq(args, "<p>x</p>");
        assert_eq!((out.as_str(), code), ("", 2), "{args:?}");
        assert!(
            err.starts_with(&format!("domq: {message}\n")),
            "{args:?}: {err}"
        );
    }
}

// --- --links / --meta --------------------------------------------------------

#[test]
fn links_output() {
    let html = format!(
        "{PAGE}<a href='javascript:go()'>js</a><a href=/i aria-label='Icon'><svg></svg></a>"
    );
    assert_eq!(
        ok(&["--links"], &html),
        "/\tHome\npost-1.html\tpost\nhttps://other.dev/x\tx\n/i\tIcon\n"
    );
    assert_eq!(
        ok(&["--links", "-B", "-j", "article"], &html),
        "[{\"url\":\"https://example.com/blog/post-1.html\",\"text\":\"post\"}]\n"
    );
    assert_eq!(
        ok(&["--links", "--jsonl", "nav, footer"], &html),
        "{\"url\":\"/\",\"text\":\"Home\"}\n{\"url\":\"https://other.dev/x\",\"text\":\"x\"}\n"
    );
    assert_eq!(ok(&["--links", "-c"], &html), "4\n");
    assert_eq!(ok(&["--links", "-1"], &html), "/\tHome\n");
    // A selector that matches a link itself keeps that link.
    assert_eq!(
        ok(&["--links", "a[href^=http]"], &html),
        "https://other.dev/x\tx\n"
    );
    assert!(usage_error(&["--links", "--meta"], PAGE).contains("cannot be combined"));
    assert!(usage_error(&["--links", "-m"], PAGE).contains("--markdown"));
}

#[test]
fn links_by_region() {
    let html = r#"<header><a href="/">Shop</a></header><nav><a href="/packs">Packs</a></nav>
      <main><h1>Packs</h1>
        <p>Daypacks and trekking packs, each tested for a season on real trails. Read the <a href="guide">fitting guide</a> first.</p>
        <p>Every pack comes with a two-year warranty and free repairs for life.</p>
        <ul class=pagination><li><a href="?page=2">2</a><li><a href="?page=2">Next ›</a></ul></main>
      <footer><a href="/privacy">Privacy</a></footer>"#;
    assert_eq!(
        ok(&["--links", "--region", "content"], html),
        "guide\tfitting guide\n"
    );
    assert_eq!(
        ok(
            &[
                "--links",
                "--region=pagination",
                "-b",
                "https://shop.example/packs",
                "-j"
            ],
            html
        ),
        concat!(
            r#"[{"url":"https://shop.example/packs?page=2","text":"2"},"#,
            r#"{"url":"https://shop.example/packs?page=2","text":"Next ›"}]"#,
            "\n"
        )
    );
    assert_eq!(ok(&["--links", "--region", "Footer", "-c"], html), "1\n");
    assert_eq!(ok(&["--links", "--region", "header", "main"], html), "");
    assert_eq!(
        ok(&["--links", "--region", "navigation"], html),
        "/packs\tPacks\n"
    );
    assert!(usage_error(&["--region", "content"], html).contains("--region needs --links"));
    assert!(
        usage_error(&["--links", "--region", "body"], html).contains("invalid --region"),
        "{}",
        usage_error(&["--links", "--region", "body"], html)
    );
}

#[test]
fn links_ignore_whitespace_skips_links_without_text() {
    let html = r#"<a href=a> </a><a href=b>b</a><a href=c><img alt=""></a><a href=d title=D></a>"#;
    assert_eq!(ok(&["--links"], html).lines().count(), 4);
    assert_eq!(ok(&["--links", "-w"], html), "b\tb\nd\tD\n");
    assert_eq!(ok(&["--links", "-w", "-c"], html), "2\n");
    assert_eq!(
        ok(&["--links", "-w", "--jsonl"], html),
        "{\"url\":\"b\",\"text\":\"b\"}\n{\"url\":\"d\",\"text\":\"D\"}\n"
    );
}

#[test]
fn links_in_nested_scopes() {
    // A link is kept once, however many matches of the scope it is inside.
    let html = "<div><div><a href=a>a</a><div><a href=b>b</a></div></div></div><a href=c>c</a>";
    assert_eq!(ok(&["--links", "div"], html), "a\ta\nb\tb\n");
    assert_eq!(ok(&["--links", "div div div"], html), "b\tb\n");
    assert_eq!(ok(&["--links", "p"], html), "");
}

#[test]
fn meta_output() {
    let html = r#"<html lang=en><head><title> A  page </title>
      <meta name=description content="About it">
      <meta name=keywords content="a, b">
      <link rel=canonical href="/p/1">
      <meta property=og:title content="OG">
      <meta property=og:image content="cover.png">
      <meta name=twitter:card content=summary>
      <link rel=alternate type=application/rss+xml href=feed.xml>
      <script type=application/ld+json>{"@type":"Article"}</script>
    </head><body><p>x</p></body></html>"#;
    assert_eq!(
        ok(&["--meta"], html),
        concat!(
            r#"{"title":"A page","description":"About it","canonical":"/p/1","lang":"en","#,
            r#""site_name":null,"image":"cover.png","author":null,"published":null,"#,
            r#""keywords":["a","b"],"og":[["og:title","OG"],["og:image","cover.png"]],"#,
            r#""twitter":[["twitter:card","summary"]],"json_ld":["{\"@type\":\"Article\"}"],"#,
            r#""feeds":["feed.xml"]}"#,
            "\n"
        )
    );
    let based = ok(&["--meta", "-b", "https://x.dev/blog/"], html);
    assert!(
        based.contains(r#""canonical":"https://x.dev/p/1""#),
        "{based}"
    );
    assert!(
        based.contains(r#""image":"https://x.dev/blog/cover.png""#),
        "{based}"
    );
    assert!(
        based.contains(r#""feeds":["https://x.dev/blog/feed.xml"]"#),
        "{based}"
    );
    // Page-level: `--main` does not narrow it.
    assert_eq!(ok(&["--meta", "--main"], html), ok(&["--meta"], html));
    assert!(usage_error(&["--meta", "p"], html).contains("SELECTOR"));
}

#[test]
fn outline_output() {
    let html = r#"<nav><a href="/">Home</a></nav><main><h1>Title</h1><button type="submit">Send</button></main>"#;
    assert_eq!(
        ok(&["--outline"], html),
        "[1] navigation\n[2]   link \"Home\" -> nav > a\n[3] main\n[4]   heading 1 \"Title\"\n[5]   button \"Send\" -> button[type=\"submit\"]\n"
    );
    assert_eq!(ok(&["--outline", "-c"], html), "5\n");
    assert_eq!(ok(&["--outline", "-1"], html), "[1] navigation\n");

    let json_out = ok(&["--outline", "-j"], html);
    assert!(json_out.starts_with("[{\"ref\":1,\"role\":\"navigation\""));
    assert!(json_out.contains("\"role\":\"button\""));
    assert!(json_out.contains("\"selector\":\"button[type=\\\"submit\\\"]\""));

    let jsonl_out = ok(&["--outline", "--jsonl"], html);
    let lines: Vec<&str> = jsonl_out.lines().collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].contains("\"role\":\"navigation\""));
    assert!(lines[4].contains("\"role\":\"button\""));

    // Scoped outline
    assert_eq!(
        ok(&["--outline", "main"], html),
        "[1] main\n[2]   heading 1 \"Title\"\n[3]   button \"Send\" -> button[type=\"submit\"]\n"
    );
    // Nested matches list each control once.
    assert_eq!(
        ok(
            &["--outline", "div"],
            "<div><div><button>X</button></div></div>"
        ),
        "[1] button \"X\" -> div > div > button\n"
    );

    // Conflicting flags
    assert!(usage_error(&["--outline", "--links"], html).contains("cannot be combined"));
    assert!(usage_error(&["--outline", "-m"], html).contains("--markdown"));
    assert!(usage_error(&["--outline", "-a", "href"], html).contains("--attribute"));
}

#[test]
fn forms_output() {
    let html = r#"<base href="https://example.com/app/">
      <form id=search action="find"><input type=search name=q aria-label="Search"></form>
      <main><form action="/login" method=post>
        <label>Email <input type=email name=email required></label>
        <button formaction="sso">SSO</button>
      </form>
      <form><input name=note></form></main>"#;
    let out = ok(&["--forms"], html);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3);
    // Without --base or -B, actions print as written.
    assert!(
        lines[0].starts_with(r#"{"action":"find","method":"get","#),
        "{out}"
    );
    assert_eq!(
        lines[1],
        concat!(
            r#"{"action":"/login","method":"post","enctype":"application/x-www-form-urlencoded","id":null,"name":null,"#,
            r#""fields":[{"name":"email","type":"email","label":"Email","value":"","required":true,"disabled":false,"readonly":false}],"#,
            r#""submit_buttons":[{"name":null,"value":null,"label":"SSO","action":"sso","method":null,"disabled":false}]}"#
        )
    );
    assert!(lines[2].starts_with(r#"{"action":"","#), "{out}");

    // -B: the <base href>; an empty action is the page (--base) itself.
    let based = ok(
        &["--forms", "-B", "-b", "https://example.com/page", "main"],
        html,
    );
    let lines: Vec<&str> = based.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].starts_with(r#"{"action":"https://example.com/login","#),
        "{based}"
    );
    assert!(
        lines[0].contains(r#""action":"https://example.com/app/sso""#),
        "{based}"
    );
    assert!(
        lines[1].starts_with(r#"{"action":"https://example.com/page","#),
        "{based}"
    );

    assert_eq!(ok(&["--forms", "-c"], html), "3\n");
    assert_eq!(ok(&["--forms", "-c", "#search"], html), "1\n");
    assert_eq!(ok(&["--forms", "-1"], html).lines().count(), 1);
    let array = ok(&["--forms", "-j"], html);
    assert!(
        array.starts_with("[{\"action\":") && array.ends_with("}]\n"),
        "{array}"
    );
    assert_eq!(ok(&["--forms", "--jsonl"], html), out);
    assert_eq!(ok(&["--forms"], "<input name=q>"), "");
    let (_, _, code) = domq(&["--forms", "--exit-status"], "<input name=q>");
    assert_eq!(code, 1);

    assert!(usage_error(&["--forms", "--links"], html).contains("cannot be combined"));
    assert!(usage_error(&["--forms", "-t"], html).contains("--text"));
    assert!(usage_error(&["--forms", "-a", "action"], html).contains("--attribute"));
}

#[test]
fn fingerprint_output() {
    let article = "<article><h1>Arena trees</h1><p>An arena stores every node in one vector \
        and links them by index, so traversal is cheap and removal is a flag. Nothing is \
        reference-counted, and a whole tree is freed at once.</p></article>";
    let page = format!("<nav><a href=/>Home</a></nav>{article}<footer>(c) 2026</footer>");
    let out = ok(&["--fingerprint"], &page);
    assert_eq!(out.len(), 17, "{out:?}");
    assert!(
        out.trim_end().chars().all(|c| c.is_ascii_hexdigit()),
        "{out}"
    );
    // The navigation and footer do not count.
    assert_eq!(ok(&["--fingerprint"], article), out);
    assert_eq!(ok(&["--fingerprint", "-t"], article), out);
    assert_eq!(
        ok(&["--fingerprint", "-j"], &page),
        format!("[\"{}\"]\n", out.trim_end())
    );
    assert_eq!(
        ok(&["--fingerprint", "--jsonl"], &page),
        format!("\"{}\"\n", out.trim_end())
    );
    // A SELECTOR: one per match, of its text.
    let two = "<p>first paragraph here</p><p>second one is different</p>";
    assert_eq!(ok(&["--fingerprint", "p"], two).lines().count(), 2);
    assert_eq!(ok(&["--fingerprint", "-c", "p"], two), "2\n");
    assert_eq!(ok(&["--fingerprint", "-1", "p"], two).lines().count(), 1);
    assert_eq!(ok(&["--fingerprint", "h1"], two), "");
    // No words at all: zero.
    assert_eq!(ok(&["--fingerprint"], ""), "0000000000000000\n");
    assert!(usage_error(&["--fingerprint", "--links"], &page).contains("cannot be combined"));
    assert!(usage_error(&["--fingerprint", "-m"], &page).contains("--markdown"));
}

#[test]
fn forms_of_several_files() {
    let dir = scratch("forms");
    let a = dir.join("a.html");
    let b = dir.join("b.html");
    std::fs::write(&a, "<form action=/a><input name=x></form>").expect("write");
    std::fs::write(&b, "<p>no form</p>").expect("write");
    let (a, b) = (a.to_string_lossy(), b.to_string_lossy());
    let out = ok(&["--forms", "-f", &a, "-f", &b], "");
    assert!(
        out.starts_with(&format!("{{\"file\":{},\"action\":\"/a\"", json(&a))),
        "{out}"
    );
    assert_eq!(out.lines().count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

// --- encoding ----------------------------------------------------------------

#[test]
fn non_utf8_input_falls_back_to_windows_1252() {
    let (out, err, code) = domq_bytes(&["-t", "p"], b"<p>caf\xe9 \x93q\x94</p>");
    assert_eq!((out.as_str(), code), ("caf\u{e9} \u{201c}q\u{201d}\n", 0));
    assert!(
        err.contains("warning: <stdin>: no charset declared") && err.contains("--encoding"),
        "{err}"
    );
}

#[test]
fn stray_invalid_byte_recovers_utf8_repro() {
    let mut input = Vec::new();
    for _ in 0..50 {
        input.extend_from_slice("<p>café naïve — “quotes” 日本語</p>".as_bytes());
    }
    input.extend_from_slice(b"<p>stray \xa0 byte</p>");
    let (out, err, code) = domq_bytes(&["-t", "-1", "p"], &input);
    assert_eq!(code, 0);
    assert_eq!(out, "café naïve — “quotes” 日本語\n");
    assert!(
        err.contains("warning: <stdin>: 1 invalid UTF-8 sequence replaced with U+FFFD"),
        "{err}"
    );
}

#[test]
fn meta_charset_is_honoured() {
    let (out, _, _) = domq_bytes(&["-t", "p"], b"<meta charset=iso-8859-1><p>\xc3\xa9</p>");
    assert_eq!(out, "\u{c3}\u{a9}\n");
}

#[test]
fn utf16_input() {
    let mut le = vec![0xFF, 0xFE];
    le.extend("<p>h\u{e9}</p>".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(domq_bytes(&["-t"], &le).0, "h\u{e9}\n");
    let be: Vec<u8> = "<p>hi</p>"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    assert_eq!(domq_bytes(&["--encoding", "utf-16be", "-t"], &be).0, "hi\n");
}

#[test]
fn unknown_encoding_is_usage_error() {
    let (out, err, code) = domq_bytes(&["--encoding=klingon", "-t"], b"<p>caf\xe9</p>");
    assert_eq!(code, 2);
    assert!(out.is_empty(), "expected empty stdout, got {out:?}");
    assert!(
        err.contains("unknown or unsupported encoding 'klingon'") && err.contains("domq --help"),
        "{err}"
    );

    let (out, err, code) = domq(&["lint", "--encoding=klingon"], "<p>x</p>");
    assert_eq!(code, 2);
    assert!(out.is_empty(), "expected empty stdout, got {out:?}");
    assert!(
        err.contains("unknown or unsupported encoding 'klingon'")
            && err.contains("domq lint --help"),
        "{err}"
    );
}

// --- deep documents ----------------------------------------------------------

/// `ok`, failing if it takes longer than `secs`. The bounds are generous
/// (debug builds, slow CI machines): the quadratic versions these guard
/// against took minutes on the same inputs.
fn ok_within(secs: u64, args: &[&str], stdin: &str) -> String {
    let start = std::time::Instant::now();
    let out = ok(args, stdin);
    let took = start.elapsed();
    assert!(took.as_secs() < secs, "{args:?} took {took:?}");
    out
}

const DEPTH: usize = 30_000;

#[test]
fn links_in_a_scope_are_linear() {
    // `<a>` does not close an open `<a>`: 30,000 links, nested 30,000 deep.
    let html = "<a href=/x>y".repeat(DEPTH);
    assert_eq!(ok_within(10, &["--links", "-c", "p"], &html), "0\n");
    assert_eq!(
        ok_within(10, &["--links", "-c", "a"], &html),
        format!("{DEPTH}\n")
    );
}

#[test]
fn extract_in_nested_scopes_is_linear() {
    let html = format!("{}<span id=s>x</span>", "<div>".repeat(DEPTH));
    let out = ok_within(
        10,
        &["div", "--jsonl", "-e", "x=span", "-e", "id=span@id[]"],
        &html,
    );
    assert_eq!(out.lines().count(), DEPTH);
    assert!(
        out.lines().all(|l| l == r#"{"x":"x","id":["s"]}"#),
        "{out:.200}"
    );
    // `-w` skips the same blank values in every scope only once.
    let blank = "<div><span> </span>".repeat(DEPTH);
    let out = ok_within(10, &["div", "--jsonl", "-w", "-e", "x=span"], &blank);
    assert!(out.lines().all(|l| l == r#"{"x":null}"#), "{out:.200}");
}

#[test]
fn lint_with_shared_end_positions_is_linear() {
    // Every `<div>` ends at the end of input, after the one `</div>`.
    let html = format!("{}{}</div>", "<div>".repeat(DEPTH), "x".repeat(100_000));
    let start = std::time::Instant::now();
    let (out, _, code) = domq(&["lint"], &html);
    assert!(start.elapsed().as_secs() < 10, "took {:?}", start.elapsed());
    assert_eq!((code, out.lines().count()), (1, DEPTH - 1));
}

// --- misc --------------------------------------------------------------------

#[test]
fn help_lists_every_flag() {
    let help = ok(&["--help"], "");
    for flag in [
        "--extract",
        "--jsonl",
        "--csv",
        "--main",
        "--links",
        "--meta",
        "--encoding",
    ] {
        assert!(help.contains(flag), "{flag}");
    }
}

#[test]
fn closed_stdout_pipe_is_not_an_error() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(["p"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all("<p>x</p>".repeat(100_000).as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn closed_stderr_pipe_does_not_panic_on_warning() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(["-t", "p"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stderr.take());
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"<p>hello \xff world</p>")
        .expect("write");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("world"));
}

fn closed_stderr() -> Stdio {
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);
    Stdio::from(writer)
}

#[test]
fn closed_stderr_pipe_does_not_panic_on_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(["lint", "nonexist.html"])
        .stderr(closed_stderr())
        .output()
        .expect("output");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn closed_stderr_pipe_does_not_panic_on_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(["--encoding", "bogus", "-t", "p"])
        .stderr(closed_stderr())
        .output()
        .expect("output");
    assert_eq!(out.status.code(), Some(2));
}

// --- lint --------------------------------------------------------------------

const LINTED: &str = "<h1 id=top>Shop</h1>
<ul><li>a<li>b</ul>
<h3 id=top>Deals</h3>
<a href=/cart><img src=cart.png width=32 height=32></a>
<button></button>
<p>ok</p></div>
";

#[test]
fn lint_reports_findings_in_document_order() {
    let (out, err, code) = domq(&["lint"], LINTED);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        out,
        "<stdin>:2:10: note: <li> implicitly closed by <li> [implicitly-closed]
<stdin>:2:15: note: <li> implicitly closed by </ul> [implicitly-closed]
<stdin>:3:1: warning: heading level skipped: <h3> after <h1> [heading-order]
<stdin>:3:1: error: duplicate id \"top\" (first used at 1:1) [duplicate-id]
<stdin>:4:1: error: <a> link has no text or accessible name [empty-link]
<stdin>:4:15: error: <img> has no alt attribute (use alt=\"\" for a decorative image) [img-alt]
<stdin>:5:1: error: <button> has no text or accessible name [empty-button]
<stdin>:6:10: warning: stray end tag with no matching open element: </div> [stray-end-tag]
"
    );
}

#[test]
fn lint_quiet_and_notes() {
    let (out, _, code) = domq(&["lint", "-q"], LINTED);
    assert_eq!(code, 1);
    assert!(!out.contains("note:"), "{out}");
    // Notes alone (valid HTML with omitted end tags) do not fail the run.
    let (out, _, code) = domq(&["lint"], "<ul><li>a<li>b</ul>");
    assert_eq!(code, 0);
    assert_eq!(out.lines().count(), 2);
    let (out, _, code) = domq(&["lint", "--quiet"], "<ul><li>a<li>b</ul>");
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn lint_clean_input() {
    let html = "<!doctype html><html lang=en><head><title>x</title></head>\
                <body><h1>Hi</h1><img src=a.png alt='' width=9 height=9><a href=/>Home</a></body></html>";
    let (out, err, code) = domq(&["lint"], html);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
}

#[test]
fn lint_json() {
    let (out, _, code) = domq(&["lint", "--format=json"], "<div>\n<img width=1 height=1>");
    assert_eq!(code, 1);
    assert_eq!(
        out,
        concat!(
            r#"[{"file":"<stdin>","line":1,"column":1,"level":"warning","rule":"unclosed-element","message":"<div> is never closed"},"#,
            r#"{"file":"<stdin>","line":2,"column":1,"level":"error","rule":"img-alt","message":"<img> has no alt attribute (use alt=\"\" for a decorative image)"}]"#,
            "\n"
        )
    );
    let (out, _, code) = domq(&["lint", "--format", "json"], "<p>fine</p>");
    assert_eq!((out.as_str(), code), ("[]\n", 0));
}

#[test]
fn lint_files() {
    let dir = std::env::temp_dir().join(format!("domq-lint-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let good = dir.join("good.html");
    let bad = dir.join("bad.html");
    std::fs::write(&good, "<p>fine</p>").expect("write");
    // Windows-1252: columns count characters of the decoded text.
    std::fs::write(&bad, b"<p>caf\xe9</p><img width=1 height=1>").expect("write");
    let (good, bad) = (good.to_str().expect("path"), bad.to_str().expect("path"));
    let missing = dir.join("missing.html");
    let missing = missing.to_str().expect("path");

    let (out, _, code) = domq(&["lint", good, bad], "");
    assert_eq!(code, 1);
    assert_eq!(
        out,
        format!(
            "{bad}:1:12: error: <img> has no alt attribute (use alt=\"\" for a decorative image) [img-alt]\n"
        )
    );
    assert_eq!(domq(&["lint", good], "").2, 0);
    // An unreadable file: exit 2, the others are still checked.
    let (out, err, code) = domq(&["lint", missing, bad], "");
    assert_eq!(code, 2);
    assert!(err.contains("missing.html"), "{err}");
    assert!(out.contains("[img-alt]"), "{out}");
    // `-` is stdin.
    let (out, _, _) = domq(&["lint", "-"], "<img width=1 height=1>");
    assert!(out.starts_with("<stdin>:1:1: error:"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lint_sarif() {
    let dir = std::env::temp_dir().join(format!("domq-lint-sarif-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("site")).expect("mkdir");
    std::fs::write(dir.join("site/a.html"), "<p>ok\n  <img width=1 height=1>").expect("write");
    let out = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args([
            "lint",
            "--format",
            "sarif",
            "--deny=implicitly-closed",
            "site",
        ])
        .current_dir(&dir)
        .output()
        .expect("run domq");
    let (stdout, stderr) = (
        String::from_utf8(out.stdout).expect("utf8"),
        String::from_utf8(out.stderr).expect("utf8"),
    );
    assert_eq!((out.status.code(), stderr.as_str()), (Some(1), ""));
    assert!(
        stdout.starts_with(concat!(
            r#"{"$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0","#,
            r#""runs":[{"tool":{"driver":{"name":"domq","version":""#,
            env!("CARGO_PKG_VERSION"),
            r#"","informationUri":"https://github.com/iamsaquib8/domq","rules":[{"id":"img-alt","#
        )),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(concat!(
            r#""columnKind":"unicodeCodePoints","results":["#,
            r#"{"ruleId":"img-alt","ruleIndex":0,"level":"error","#,
            r#""message":{"text":"<img> has no alt attribute (use alt=\"\" for a decorative image)"},"#,
            r#""locations":[{"physicalLocation":{"artifactLocation":{"uri":"site/a.html"},"#,
            r#""region":{"startLine":2,"startColumn":3}}}]},"#,
            r#"{"ruleId":"implicitly-closed","ruleIndex":28,"level":"error","#,
            r#""message":{"text":"<p> implicitly closed by the end of input"},"#,
            r#""locations":[{"physicalLocation":{"artifactLocation":{"uri":"site/a.html"},"#,
            r#""region":{"startLine":2,"startColumn":25}}}]}]}]}"#,
            "\n"
        )),
        "{stdout}"
    );
    // A clean run is a valid log with no results.
    let (out, err, code) = domq(&["lint", "--format=sarif", "--summary"], "<p>ok</p>");
    assert_eq!(code, 0);
    assert!(out.ends_with("\"results\":[]}]}\n"), "{out}");
    assert_eq!(err, "0 errors, 0 warnings, 0 notes in 1 file\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lint_directories_and_globs() {
    let dir = std::env::temp_dir().join(format!("domq-lint-dirs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (file, html) in [
        ("index.html", "<img width=1 height=1>"),
        ("docs/b.html", "<a href=/></a>"),
        ("docs/a.htm", "<button></button>"),
        ("docs/notes.md", "<img>"),
        ("docs/deep/er/c.HTML", "<p>fine</p>"),
        (".git/x.html", "<img>"),
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, html).expect("write");
    }
    let d = dir.to_str().expect("path");
    let sep = std::path::MAIN_SEPARATOR;
    let expected = format!(
        "{d}{sep}docs{sep}a.htm:1:1: error: <button> has no text or accessible name [empty-button]\n\
         {d}{sep}docs{sep}b.html:1:1: error: <a> link has no text or accessible name [empty-link]\n\
         {d}{sep}index.html:1:1: error: <img> has no alt attribute (use alt=\"\" for a decorative image) [img-alt]\n"
    );
    // A directory: its HTML files at any depth, sorted, hidden ones skipped.
    let (out, err, code) = domq(&["lint", d], "");
    assert_eq!((out.as_str(), code), (expected.as_str(), 1), "{err}");
    assert_eq!(err, "3 errors, 0 warnings, 0 notes in 4 files\n");
    // A quoted glob, expanded by domq itself: the same files.
    let (out, _, code) = domq(&["lint", &format!("{d}{sep}**{sep}*.htm*")], "");
    assert_eq!((out.as_str(), code), (expected.as_str(), 1));
    let (out, _, _) = domq(&["lint", &format!("{d}{sep}*{sep}?.html")], "");
    assert!(
        out.starts_with(&format!("{d}{sep}docs{sep}b.html:1:1:")) && out.lines().count() == 1,
        "{out}"
    );
    // A pattern that matches nothing: exit 2, the other inputs still checked.
    let pattern = format!("{d}{sep}**{sep}*.xml");
    let (out, err, code) = domq(&["lint", &pattern, "-"], "<img width=1 height=1>");
    assert_eq!(code, 2);
    assert!(
        err.contains(&format!("domq: no files match '{pattern}'")),
        "{err}"
    );
    assert!(out.starts_with("<stdin>:1:1: error:"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lint_usage() {
    let err = usage_error(&["lint", "--format", "xml"], "");
    assert!(
        err.contains("--format") && err.contains("domq lint --help"),
        "{err}"
    );
    assert!(usage_error(&["lint", "--bogus"], "").contains("--bogus"));
    assert!(usage_error(&["lint", "--format"], "").contains("needs a value"));
    let help = ok(&["lint", "--help"], "");
    for rule in [
        "img-alt",
        "empty-link",
        "empty-button",
        "duplicate-id",
        "heading-order",
        "implicitly-closed",
        "unclosed-element",
        "mismatched-end-tag",
        "EXIT CODES",
    ] {
        assert!(help.contains(rule), "{rule}");
    }
    assert!(ok(&["--help"], "").contains("domq lint"));
}

#[test]
fn lint_missing_id_references() {
    let (out, _, code) = domq(
        &["lint"],
        "<a href=/ aria-labelledby=nothere></a>\n<a href=#gone>Skip</a>",
    );
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:1:1: error: <a> link has no text or accessible name [empty-link]\n\
         <stdin>:1:1: error: aria-labelledby refers to id \"nothere\", which does not exist [missing-id-ref]\n\
         <stdin>:2:1: warning: in-page link to \"#gone\" has no target (no such id or <a name>) [missing-anchor]\n"
    );
    let html = "<a href=#main>Skip</a><label for=q>Search</label><input id=q>\
                <main id=main><button aria-labelledby=t></button><h1 id=t>Go</h1></main>";
    assert_eq!(domq(&["lint"], html), (String::new(), String::new(), 0));
}

#[test]
fn lint_document_form_and_aria_rules() {
    let html = "<!doctype html>\n<html><head></head><body>\n\
                <form><input name=q><button>Go</button></form>\n\
                <a href=/><button type=button>x</button></a><iframe src=/map></iframe>\n\
                <div role=buton tabindex=2 aria-labeledby=t>t</div><center>c</center>\n\
                <img src=a.png alt=''><a href=https://example.com/ target=_blank>e</a>\n\
                <table><tr><td>1<td>2<tr><td>3<td>4</table>";
    let (out, err, code) = domq(&["lint", "-q"], html);
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:2:1: error: <html> has no lang attribute [html-lang]
<stdin>:2:7: error: document has no <title> [missing-title]
<stdin>:3:7: error: <input> has no label [form-label]
<stdin>:4:11: error: <button> is inside another interactive element (<a> at 4:1) [nested-interactive]
<stdin>:4:45: error: <iframe> has no title [iframe-title]
<stdin>:5:1: error: role \"buton\" is not an ARIA role (did you mean \"button\"?) [invalid-role]
<stdin>:5:1: error: aria-labeledby is not an ARIA attribute (did you mean aria-labelledby?) [invalid-aria-attr]
<stdin>:5:1: warning: tabindex=2 moves this element ahead in the focus order (use 0 or -1) [positive-tabindex]
<stdin>:5:52: warning: <center> is obsolete: use CSS [deprecated-element]
<stdin>:7:1: warning: <table> of 2 rows and 2 columns has no header cells (<th>); a layout table takes role=presentation [table-header]
"
    );
    assert_eq!(err, "7 errors, 3 warnings in 1 file\n");
    // The notes, and --allow / --deny on the new rules.
    let (out, _, code) = domq(
        &[
            "lint",
            "--allow=html-lang,missing-title,form-label,nested-interactive,iframe-title",
            "--allow=invalid-role,invalid-aria-attr,positive-tabindex,deprecated-element",
            "--allow=table-header,implicitly-closed",
            "--deny=target-blank",
        ],
        html,
    );
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:3:21: note: <button> in a form has no type, so it submits the form (add type=submit or type=button) [button-type]
<stdin>:6:1: note: <img> has no width and height, so the page shifts when it loads [img-dimensions]
<stdin>:6:23: error: target=_blank without rel=noopener: in older browsers the page it opens can navigate this one [target-blank]
"
    );
    // SARIF lists every rule, the new ones too.
    let (out, _, _) = domq(&["lint", "--format=sarif"], "<p>ok</p>");
    for rule in [
        "html-lang",
        "missing-title",
        "form-label",
        "iframe-title",
        "nested-interactive",
        "invalid-role",
        "invalid-aria-attr",
        "positive-tabindex",
        "table-header",
        "deprecated-element",
        "img-dimensions",
        "button-type",
        "target-blank",
    ] {
        assert!(out.contains(&format!(r#"{{"id":"{rule}","#)), "{rule}");
    }
}

/// `domq` with `args` and `stdin`, run in `dir`.
fn domq_in(dir: &std::path::Path, args: &[&str], stdin: &str) -> (String, String, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn domq");
    if let Err(e) = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
    {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    let out = child.wait_with_output().expect("wait");
    (
        String::from_utf8(out.stdout).expect("utf8 stdout"),
        String::from_utf8(out.stderr).expect("utf8 stderr"),
        out.status.code().unwrap_or(-1),
    )
}

#[test]
fn lint_inline_suppressions() {
    let html = "<!-- domq-disable-next-line img-alt -- the CMS writes these -->\n\
                <img src=a.png width=1 height=1>\n\
                <!-- domq-disable empty-link, heading-order -->\n\
                <a href=/></a><h1>a</h1><h3>b</h3>\n\
                <!-- domq-enable -->\n\
                <a href=/x></a>\n\
                <!-- domq-disable-next-line empty-button -->\n\
                <p>x</p>";
    let (out, err, code) = domq(&["lint"], html);
    assert_eq!(code, 1, "{err}");
    assert_eq!(
        out,
        "<stdin>:6:1: error: <a> link has no text or accessible name [empty-link]
<stdin>:7:1: note: domq-disable-next-line empty-button suppresses nothing [unused-suppression]
"
    );
    // Unused suppressions are notes: -q hides them, --allow turns them off,
    // --deny makes them fail the run.
    let html = "<!-- domq-disable img-alts -->\n<p>x</p>";
    let (out, _, code) = domq(&["lint"], html);
    assert_eq!(
        (out.as_str(), code),
        (
            "<stdin>:1:1: note: domq-disable names unknown rule \"img-alts\" (did you mean \"img-alt\"?) [unused-suppression]\n",
            0
        )
    );
    assert_eq!(domq(&["lint", "-q"], html).0, "");
    assert_eq!(domq(&["lint", "--allow=unused-suppression"], html).0, "");
    assert_eq!(domq(&["lint", "--deny=unused-suppression"], html).2, 1);
    // --deny cannot bring a suppressed finding back.
    let (out, _, code) = domq(
        &["lint", "--deny", "img-alt"],
        "<!-- domq-disable-next-line img-alt -->\n<img src=a width=1 height=1>",
    );
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn lint_config_file() {
    let dir = std::env::temp_dir().join(format!("domq-lint-config-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let sub = dir.join("site").join("docs");
    std::fs::create_dir_all(&sub).expect("mkdir");
    std::fs::write(
        dir.join(".domqlint"),
        "# levels for this site\nheading-order = error   # strict\nimg-alt = warning\n\
         img-dimensions = off\n",
    )
    .expect("write");
    let html = "<h1>a</h1><h3>b</h3><img src=a>";
    let strict = "<stdin>:1:11: error: heading level skipped: <h3> after <h1> [heading-order]
<stdin>:1:21: warning: <img> has no alt attribute (use alt=\"\" for a decorative image) [img-alt]
";
    // Found in the current directory, or the nearest parent with one.
    for cwd in [&dir, &sub] {
        let (out, err, code) = domq_in(cwd, &["lint"], html);
        assert_eq!((out.as_str(), code), (strict, 1), "{err}");
        assert_eq!(err, "1 error, 1 warning, 0 notes in 1 file\n");
    }
    // --allow / --deny override it.
    let (out, _, _) = domq_in(
        &sub,
        &["lint", "--allow=heading-order", "--deny", "img-alt"],
        html,
    );
    assert_eq!(
        out,
        "<stdin>:1:21: error: <img> has no alt attribute (use alt=\"\" for a decorative image) [img-alt]\n"
    );
    // --no-config: the default levels.
    let (out, _, _) = domq_in(&sub, &["lint", "--no-config"], html);
    assert!(
        out.contains("warning: heading level skipped")
            && out.contains("error: <img> has no alt")
            && out.contains("[img-dimensions]"),
        "{out}"
    );
    // --config names another file, relative to the current directory.
    std::fs::write(
        sub.join("ci.domqlint"),
        "img-alt = off\nimg-dimensions = off\n",
    )
    .expect("write");
    let (out, _, code) = domq_in(&sub, &["lint", "--config", "ci.domqlint"], html);
    assert_eq!(
        (out.as_str(), code),
        (
            "<stdin>:1:11: warning: heading level skipped: <h3> after <h1> [heading-order]\n",
            1
        )
    );
    // A bad file is a usage error: exit 2, nothing checked.
    std::fs::write(sub.join(".domqlint"), "img-alt = off\nimg-alts = off\n").expect("write");
    let (out, err, code) = domq_in(&sub, &["lint"], html);
    assert_eq!(
        (out.as_str(), err.as_str(), code),
        (
            "",
            "domq: .domqlint:2: unknown lint rule 'img-alts' (did you mean 'img-alt'?)\n",
            2
        )
    );
    let (_, err, code) = domq_in(&sub, &["lint", "--config", "missing.domqlint"], html);
    assert_eq!(code, 2);
    assert!(err.starts_with("domq: reading missing.domqlint: "), "{err}");
    let err = usage_error(&["lint", "--config=a", "--no-config"], "");
    assert!(err.contains("cannot be combined"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lint_links_in_a_static_site() {
    let dir = std::env::temp_dir().join(format!("domq-lint-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let page = |title: &str, body: &str| {
        format!("<!doctype html><html lang=en><title>{title}</title>{body}</html>")
    };
    for (file, content) in [
        ("public/css/site.css", "x".to_string()),
        ("public/img/logo one.png", "x".to_string()),
        ("public/img/a.png", "x".to_string()),
        ("public/about.html", page("About", "")),
        (
            "public/guide.html",
            page(
                "Guide",
                "<h1 id=install>I</h1><a name=old></a><h2 id=café>C</h2>",
            ),
        ),
        (
            "public/docs/index.html",
            page(
                "Docs",
                "<a href=../index.html>h</a><a href=./>s</a><a href=../guide#old>g</a>",
            ),
        ),
        (
            "public/index.html",
            page(
                "Home",
                "\n<link rel=stylesheet href=/css/site.css><link rel=stylesheet href=/css/gone.css>\
                 \n<a href=about>a</a><a href=docs/>d</a><a href=docs>d</a><a href=blog/>b</a>\
                 \n<img src='img/logo%20one.png' alt=''><img src=img/nope.png alt=''>\
                 \n<img srcset='img/a.png 1x, img/gone@2x.png 2x' src=img/a.png alt=''>\
                 \n<a href='guide.html?x=1#install'>g</a><a href=guide.html#nope>g</a>\
                 <a href='guide#caf%C3%A9'>g</a>\
                 \n<a href=https://example.com/>x</a><a href=mailto:a@b.c>m</a><a href=#top>t</a>\
                 <a href='{{ url }}'>t</a><a href=?page=2>p</a><a href=/../../about.html>a</a>\
                 \n<a href=missing>m</a>\
                 \n<!-- domq-disable-next-line broken-link -->\n<a href=also-missing.html>m</a>",
            ),
        ),
    ] {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, content).expect("write");
    }
    let sep = std::path::MAIN_SEPARATOR;
    let p = |path: &str| path.replace('/', &sep.to_string());
    let relative = format!(
        "{index}:3:57: error: href=\"blog/\" is a broken link (no {blog}) [broken-link]
{index}:4:38: error: src=\"img/nope.png\" is a broken link (no {nope}) [broken-link]
{index}:5:1: error: srcset=\"img/gone@2x.png\" is a broken link (no {gone}) [broken-link]
{index}:6:39: warning: link to \"guide.html#nope\" has no target ({guide} has no such id or <a name>) [missing-anchor]
{index}:8:1: error: href=\"missing\" is a broken link (no {missing} or {missing}.html) [broken-link]
",
        index = p("public/index.html"),
        blog = p("public/blog/index.html"),
        nope = p("public/img/nope.png"),
        gone = p("public/img/gone@2x.png"),
        guide = p("public/guide.html"),
        missing = p("public/missing"),
    );
    // Without --root, paths starting with / are not checked.
    let (out, err, code) = domq_in(&dir, &["lint", "-q", "public"], "");
    assert_eq!((out.as_str(), code), (relative.as_str(), 1), "{err}");
    // With it, they are (and `..` stops at the root).
    let (out, _, _) = domq_in(&dir, &["lint", "-q", "--root", "public", "public"], "");
    assert_eq!(
        out,
        format!(
            "{}:2:41: error: href=\"/css/gone.css\" is a broken link (no {}) [broken-link]\n{relative}",
            p("public/index.html"),
            p("public/css/gone.css")
        )
    );
    // A rule like the others: --allow turns it off; stdin has no links to
    // check; a --root that is no directory is a usage error.
    let (out, _, code) = domq_in(
        &dir,
        &["lint", "-q", "--allow=broken-link,missing-anchor", "public"],
        "",
    );
    assert_eq!((out.as_str(), code), ("", 0));
    let html = std::fs::read_to_string(dir.join("public/index.html")).expect("read");
    let (out, _, code) = domq_in(&dir, &["lint", "-q"], &html);
    assert_eq!((out.as_str(), code), ("", 0));
    let (_, err, code) = domq_in(&dir, &["lint", "--root", "nope", "public"], "");
    assert_eq!(
        (err.as_str(), code),
        ("domq: --root: no directory 'nope'\n", 2)
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lint_allow_and_deny_rules() {
    // `--allow` drops a rule, and the exit code follows what is left.
    let (out, err, code) = domq(
        &["lint", "--allow", "heading-order"],
        "<h1>a</h1><h3>b</h3>",
    );
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
    // `--deny` turns notes into errors that fail the run, also under -q.
    let (out, _, code) = domq(
        &["lint", "-q", "--deny", "implicitly-closed"],
        "<ul><li>a<li>b</ul>",
    );
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:1:10: error: <li> implicitly closed by <li> [implicitly-closed]\n\
         <stdin>:1:15: error: <li> implicitly closed by </ul> [implicitly-closed]\n"
    );
    // Lists, repeats, and the last word on a rule wins.
    let (out, _, code) = domq(
        &[
            "lint",
            "--deny=heading-order,stray-end-tag",
            "--allow",
            "heading-order, img-alt",
            "--allow=implicitly-closed",
            "--allow=empty-link,empty-button",
        ],
        LINTED,
    );
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:3:1: error: duplicate id \"top\" (first used at 1:1) [duplicate-id]\n\
         <stdin>:6:10: error: stray end tag with no matching open element: </div> [stray-end-tag]\n"
    );
    // JSON reports the level a rule ends up with.
    let (out, _, _) = domq(
        &["lint", "--format=json", "--deny", "unknown-entity"],
        "<p>&bogus;</p>",
    );
    assert!(
        out.contains(r#""level":"error","rule":"unknown-entity""#),
        "{out}"
    );
    // Unknown rules are usage errors.
    let err = usage_error(&["lint", "--allow", "img-alts"], "");
    assert!(
        err.contains("unknown lint rule 'img-alts'") && err.contains("domq lint --help"),
        "{err}"
    );
    assert!(usage_error(&["lint", "--deny"], "").contains("needs a value"));
}

#[test]
fn lint_summary() {
    // In text mode the summary follows on stderr when anything was reported.
    let (_, err, code) = domq(&["lint"], LINTED);
    assert_eq!(
        (err.as_str(), code),
        ("4 errors, 2 warnings, 2 notes in 1 file\n", 1)
    );
    let (_, err, _) = domq(&["lint", "-q", "--allow", "duplicate-id"], LINTED);
    assert_eq!(err, "3 errors, 2 warnings in 1 file\n");
    let (_, err, code) = domq(&["lint"], "<ul><li>a</ul>");
    assert_eq!(
        (err.as_str(), code),
        ("0 errors, 0 warnings, 1 note in 1 file\n", 0)
    );
    // Nothing reported: no summary, unless asked for.
    assert_eq!(domq(&["lint", "-q"], "<ul><li>a</ul>").1, "");
    let (out, err, code) = domq(&["lint", "--summary", "-", "-"], "<p>fine</p>");
    assert_eq!(
        (out.as_str(), err.as_str(), code),
        ("", "0 errors, 0 warnings, 0 notes in 2 files\n", 0)
    );
    // JSON keeps stdout machine-readable, and stderr quiet unless asked.
    let (out, err, _) = domq(&["lint", "--format=json"], LINTED);
    assert!(out.starts_with('[') && err.is_empty(), "{err}");
    let (out, err, _) = domq(
        &["lint", "--format=json", "--summary"],
        "<img width=1 height=1>",
    );
    assert!(out.starts_with('['), "{out}");
    assert_eq!(err, "1 error, 0 warnings, 0 notes in 1 file\n");
    // Unreadable files are counted.
    let (_, err, code) = domq(
        &["lint", "no-such-file.html", "-"],
        "<img width=1 height=1>",
    );
    assert_eq!(code, 2);
    assert!(
        err.ends_with("1 error, 0 warnings, 0 notes in 1 file; 1 input could not be checked\n"),
        "{err}"
    );
}

#[test]
fn lint_accepts_end_tags_with_junk() {
    // `</span` cut off by the end of input still closes the `<span>`.
    let (out, _, code) = domq(&["lint", "-q"], "<div><span>x</span");
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:1:1: warning: <div> is never closed [unclosed-element]\n\
         <stdin>:1:13: warning: unterminated tag [unterminated-tag]\n"
    );
    // Attributes, a `/` or any amount of whitespace in an end tag: valid.
    let spaces = " ".repeat(64);
    for end_tag in [
        "</span foo>",
        "</span/>",
        "</Span\n>",
        &format!("</span{spaces}>"),
    ] {
        let html = format!("<ul><li><span>x{end_tag}<li>y</ul>");
        let (out, _, code) = domq(&["lint", "-q"], &html);
        assert_eq!((out.as_str(), code), ("", 0), "{html}");
    }
    // `<div><div>x</div>`: the `</div>` closes the inner one only.
    let (out, _, code) = domq(&["lint"], "<div><div>x</div>");
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "<stdin>:1:1: warning: <div> is never closed [unclosed-element]\n"
    );
}

#[test]
fn lint_is_only_a_subcommand_in_first_position() {
    assert_eq!(ok(&["--", "lint"], "<lint>x</lint>"), "<lint>x</lint>\n");
    assert_eq!(ok(&["-c", "lint"], "<lint>x</lint>"), "1\n");
}

#[test]
fn mcp_server_over_stdio() {
    let requests = [
        r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"markdown","arguments":{"html":"<h1>Hi</h1><p>A <a href=x>link</a>"}}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"markdown","arguments":{"html":"<p>A <a href=x>link</a> and <img src=y.png alt=cat></p>","links":"reference","images":"alt"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"chunks","arguments":{"html":"<h1>Guide</h1><p><a href=/page>Link</a></p>","base_url":"https://example.com/","links":"footer"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"outline","arguments":{"html":"<nav><a href=/>Home</a></nav>"}}}"#,
    ];
    let (out, err, code) = domq(&["mcp"], &(requests.join("\n") + "\n"));
    assert_eq!(code, 0, "stderr: {err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 6, "{out}");
    assert!(
        lines[0].starts_with(r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2025-11-25""#),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains(r##""text":"# Hi\n\nA [link](x)""##),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains(r#""resultType":"complete","supportedVersions":["2026-07-28""#),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].contains(r##""text":"A [link][1] and cat\n\n[1]: x""##),
        "{}",
        lines[3]
    );
    assert!(
        // `chunks` ignores the link style: a chunk stands alone.
        lines[4].contains(r##"[Link](https://example.com/page)"##),
        "{}",
        lines[4]
    );
    assert!(
        lines[5].contains("navigation")
            && lines[5].contains("structuredContent")
            && lines[5].contains("link"),
        "{}",
        lines[5]
    );
}

#[test]
fn chunks_for_rag() {
    let page = "<nav><a href=/>Home</a></nav><article><h1>Guide</h1><p>Intro text here.</p>\
                <h2>Install</h2><p>Run the <a href=/i>installer</a> now.</p></article>";
    let guide = r###"{"context":"Guide","heading_path":["Guide"],"markdown":"# Guide\n\nIntro text here.","estimated_tokens":6}"###;
    let install = r###"{"context":"Guide > Install","heading_path":["Guide","Install"],"markdown":"## Install\n\nRun the [installer](https://e.com/i) now.","estimated_tokens":13}"###;
    // JSON Lines by default, an array with -j, a count with -c.
    assert_eq!(
        ok(&["--chunks", "--main", "-b", "https://e.com/"], page),
        format!("{guide}\n{install}\n")
    );
    assert_eq!(
        ok(&["--chunks", "--main", "-b", "https://e.com/", "-j"], page),
        format!("[{guide},{install}]\n")
    );
    assert_eq!(ok(&["--chunks", "-c"], page), "3\n");
    assert_eq!(ok(&["--chunks", "-c", "--max-chars", "20"], page), "5\n");
    assert_eq!(
        ok(&["--chunks", "-1", "h2"], page),
        "{\"context\":\"Install\",\"heading_path\":[\"Install\"],\"markdown\":\"## Install\",\"estimated_tokens\":3}\n"
    );
    let (out, _, code) = domq(&["--chunks", "--exit-status", "video"], page);
    assert_eq!((out.as_str(), code), ("", 1));
    // The same chunks as the MCP `chunks` tool, for the same arguments.
    for (cli, mcp) in [
        (&["--max-chars", "30"][..], r#""max_chars":30"#),
        (
            &["article", "--max-chars", "45"],
            r#""max_chars":45,"selector":"article""#,
        ),
    ] {
        let mut args = vec!["--chunks", "-j"];
        args.extend(cli);
        let array = ok(&args, page);
        let request = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"_meta":{{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{{}}}},"name":"chunks","arguments":{{"html":{},{mcp}}}}}}}"#,
            json(page)
        );
        let response = ok(&["mcp"], &(request + "\n"));
        let expected = format!("\"next_cursor\":null,\"chunks\":{}}}", array.trim_end());
        assert!(
            response.contains(&expected),
            "{cli:?}:\n{response}\n{expected}"
        );
    }
}

#[test]
fn mcp_help_and_usage() {
    assert!(ok(&["mcp", "--help"], "").contains("claude mcp add domq -- domq mcp"));
    let (_, err, code) = domq(&["mcp", "--port", "1"], "");
    assert_eq!(code, 2);
    assert!(
        err.contains("unknown mcp option '--port'") && err.contains("domq mcp --help"),
        "{err}"
    );
    // An element named <mcp> is still reachable.
    assert_eq!(ok(&["--", "mcp"], "<mcp>x</mcp>"), "<mcp>x</mcp>\n");
}

#[test]
fn book_cli_page_matches_help() {
    // The docs site's CLI reference is the help text; regenerate it with
    // `sh book/gen-cli.sh`. (Skipped outside the repository.)
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../book/src/cli.md");
    let Ok(page) = std::fs::read_to_string(path) else {
        return;
    };
    for args in [
        &["--help"][..],
        &["lint", "--help"],
        &["diff", "--help"],
        &["llms-txt", "--help"],
        &["mcp", "--help"],
        &["serve", "--help"],
    ] {
        let help = ok(args, "");
        assert!(
            page.contains(&help),
            "book/src/cli.md is out of date for `domq {}`: run `sh book/gen-cli.sh`",
            args.join(" ")
        );
    }
}

// --- domq diff ---------------------------------------------------------------

/// Write `files` (name, contents) into a fresh scratch directory.
fn files_in(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = scratch(name);
    for (file, contents) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, contents).expect("write");
    }
    dir
}

const BEFORE: &str = "<!doctype html>
<html>
<head><title>Shop</title></head>
<body>
  <main>
    <h1>Hello</h1>
    <p class=\"intro big\" id=lead>Welcome  to the shop.</p>
    <ul>
      <li>Tea</li>
      <li>Coffee</li>
    </ul>
  </main>
  <footer><p>(c) 2025</p></footer>
</body>
</html>
";

/// The same page re-rendered: other indentation, attribute and class
/// order, a comment, and three real changes.
const AFTER: &str = "<!doctype html>
<html><head><title>Shop</title></head><body>
<!-- rendered at 12:00 -->
<main>
<h1>Hello, world</h1>
<p id=\"lead\" class=\"big intro\">Welcome to the shop.</p>
<ul><li>Tea</li><li>Coffee</li><li>Cocoa</li></ul>
</main>
<footer><p>(c) 2026</p></footer>
</body></html>
";

#[test]
fn diff_reports_structural_changes() {
    let dir = files_in("diff", &[("a.html", BEFORE), ("b.html", AFTER)]);
    let (a, b) = (dir.join("a.html"), dir.join("b.html"));
    let (a, b) = (a.to_str().expect("utf-8"), b.to_str().expect("utf-8"));
    let (out, err, code) = domq(&["diff", a, b], "");
    assert_eq!((code, err.as_str()), (1, ""));
    assert_eq!(
        out,
        format!(
            "--- {a}\n+++ {b}\n\
             @@ -6 +5 @@ body > main > h1: text\n- Hello\n+ Hello, world\n\
             @@ +7 @@ body > main > ul > li:nth-of-type(3): added\n+ <li>Cocoa</li>\n\
             @@ -13 +9 @@ body > footer > p: text\n- (c) 2025\n+ (c) 2026\n"
        )
    );
    // The same document, however it is formatted, is no change.
    let (out, _, code) = domq(&["diff", a, a], "");
    assert_eq!((out.as_str(), code), ("", 0));
    // stdin is '-'.
    let (out, _, code) = domq(&["diff", "-q", a, "-"], AFTER);
    assert_eq!((out, code), (format!("Files {a} and <stdin> differ\n"), 1));
    assert_eq!(domq(&["diff", "--brief", "-", b], AFTER).2, 0);
    // Comments count with --comments.
    assert_eq!(
        domq(
            &["diff", "--comments", "-", b],
            &AFTER.replace("12:00", "13:00")
        )
        .0,
        format!(
            "--- <stdin>\n+++ {b}\n@@ -3 +3 @@ body: comment\n- rendered at 13:00\n+ rendered at 12:00\n"
        )
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn diff_json_and_attributes() {
    let a = "<p class=a hidden>x</p><img src=a.png>";
    let dir = files_in("diff-json", &[("a.html", a)]);
    let path = dir.join("a.html");
    let path = path.to_str().expect("utf-8");
    let (out, _, code) = domq(&["diff", "--json", path, "-"], "<p class=b title=t>x</p>");
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "[{\"change\":\"attribute\",\"path\":\"p\",\"line_a\":1,\"line_b\":1,\"name\":\"class\",\"old\":\"a\",\"new\":\"b\"},\
         {\"change\":\"attribute\",\"path\":\"p\",\"line_a\":1,\"line_b\":1,\"name\":\"hidden\",\"old\":\"\",\"new\":null},\
         {\"change\":\"attribute\",\"path\":\"p\",\"line_a\":1,\"line_b\":1,\"name\":\"title\",\"old\":null,\"new\":\"t\"},\
         {\"change\":\"removed\",\"path\":\"img\",\"line_a\":1,\"line_b\":null,\"html\":\"<img src=\\\"a.png\\\">\"}]\n"
    );
    let (out, _, code) = domq(&["diff", "-j", path, "-"], a);
    assert_eq!((out.as_str(), code), ("[]\n", 0));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn diff_usage_and_read_errors() {
    for (args, message) in [
        (
            &["diff", "a.html"][..],
            "domq diff compares two documents, A and B (got 1)",
        ),
        (
            &["diff", "-", "-"],
            "only one of A and B can be '-' (stdin)",
        ),
        (
            &["diff", "--colour", "a", "b"],
            "unknown diff option '--colour'",
        ),
    ] {
        let (_, err, code) = domq(args, "");
        assert_eq!(code, 2, "{args:?}");
        assert!(
            err.contains(message) && err.contains("domq diff --help"),
            "{err}"
        );
    }
    let (out, err, code) = domq(&["diff", "/no/such/a.html", "-"], "<p>x</p>");
    assert_eq!((out.as_str(), code), ("", 2));
    assert!(err.starts_with("domq: reading /no/such/a.html:"), "{err}");
}

// --- domq llms-txt -----------------------------------------------------------

/// A page of a Docusaurus build (classic theme, simplified).
fn docusaurus_page(title: &str, description: Option<&str>, body: &str, head: &str) -> String {
    let description = description
        .map(|d| format!("<meta name=\"description\" content=\"{d}\">"))
        .unwrap_or_default();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         {description}{head}<meta property=\"og:title\" content=\"{title}\"></head>\
         <body><div id=\"__docusaurus\"><nav class=\"navbar\"><a href=\"/\">My Site</a> \
         <a href=\"/docs/intro/\">Docs</a> <a href=\"/blog/\">Blog</a></nav>\
         <div class=\"main-wrapper\"><aside class=\"theme-doc-sidebar-container\"><ul>\
         <li><a href=\"/docs/intro/\">Intro</a></li></ul></aside>\
         <main class=\"docMainContainer\"><article><div class=\"theme-doc-markdown markdown\">{body}\
         </div></article></main></div><footer class=\"footer\">Copyright 2026 My Site.</footer>\
         </div></body></html>"
    )
}

/// A page of an MkDocs build (default theme, simplified).
fn mkdocs_page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"description\" content=\"Project documentation with Markdown.\">\
         <title>{title}</title></head><body><div class=\"navbar\"><a class=\"navbar-brand\" \
         href=\"..\">MkDocs</a><ul class=\"nav\"><li><a href=\"..\">Home</a></li>\
         <li><a href=\"../user-guide/writing-your-docs/\">Writing</a></li></ul></div>\
         <div class=\"container\"><div class=\"col-md-3\"><div class=\"bs-sidebar\">\
         <ul><li><a href=\"#\">Contents</a></li></ul></div></div>\
         <div class=\"col-md-9\" role=\"main\">{body}</div></div>\
         <footer><p>Documentation built with MkDocs.</p></footer></body></html>"
    )
}

/// Check `text` against the llms.txt format: an H1, an optional
/// blockquote, then H2 sections of `- [name](url)` or `- [name](url): notes`
/// list items. Returns the (section, name, url) entries.
fn llms_txt_entries(text: &str) -> Vec<(String, String, String)> {
    let mut lines = text.lines();
    assert!(
        lines
            .next()
            .is_some_and(|l| l.starts_with("# ") && l.len() > 2),
        "{text}"
    );
    let (mut section, mut entries) = (String::new(), Vec::new());
    for line in lines {
        if line.is_empty() || (section.is_empty() && line.starts_with("> ")) {
            continue;
        }
        if let Some(name) = line.strip_prefix("## ") {
            section = name.to_string();
            continue;
        }
        assert!(!section.is_empty(), "a list before any section: {line}");
        let item = line.strip_prefix("- [").expect("a list item");
        let (name, rest) = item.split_once("](").expect("a link");
        let (url, notes) = rest.split_once(')').expect("a closed link");
        assert!(!url.contains([' ', '<', '>']), "{url}");
        assert!(notes.is_empty() || notes.starts_with(": "), "{line}");
        entries.push((section.clone(), name.to_string(), url.to_string()));
    }
    entries
}

#[test]
fn llms_txt_for_a_docusaurus_build() {
    let intro = r##"<header><h1>Tutorial Intro<a href="#" class="hash-link">#</a></h1></header><p>Let's discover <strong>Docusaurus in less than 5 minutes</strong>, then <a href="../tutorial/create-a-page/">create a page</a> or read <a href="#start">below</a>.</p><h2 id="start">Getting Started</h2><p>Run <code>npm init docusaurus</code> to create a new site from a template.</p>"##;
    let page = docusaurus_page(
        "Create a Page | My Site",
        Some("Add Markdown or React files to src/pages."),
        "<header><h1>Create a Page</h1></header><p>Add <strong>Markdown or React</strong> files to <code>src/pages</code> to create a standalone page, and the site picks it up without any configuration.</p>",
        "",
    );
    let post = |t: &str| {
        docusaurus_page(
            &format!("{t} | My Site"),
            None,
            &format!(
                "<header><h1>{t}</h1></header><p>Docusaurus blogging features are powered by the blog plugin; add Markdown files to the blog directory.</p>"
            ),
            "",
        )
    };
    let dir = files_in(
        "llms-docusaurus",
        &[
            (
                "index.html",
                &docusaurus_page(
                    "Hello from My Site | My Site",
                    Some("Dinosaurs are cool"),
                    "<header><h1>My Site</h1><p>Dinosaurs are cool</p></header><section><h2>Easy to use</h2><p>Docusaurus was designed from the ground up to be easily installed and used to get a website running quickly.</p></section>",
                    "",
                ),
            ),
            (
                "docs/intro/index.html",
                &docusaurus_page(
                    "Tutorial Intro | My Site",
                    Some("Let's discover Docusaurus in less than 5 minutes."),
                    intro,
                    "",
                ),
            ),
            ("docs/tutorial/create-a-page/index.html", &page),
            ("blog/welcome/index.html", &post("Welcome")),
            ("blog/first-post/index.html", &post("First Blog Post")),
            ("blog/tags/index.html", &post("Tags")),
            ("404.html", &post("Page Not Found")),
            (
                "search/index.html",
                &docusaurus_page(
                    "Search | My Site",
                    None,
                    "<h1>Search the documentation</h1><p>Type a query to search this site and see the results listed here as you type.</p>",
                    "<meta name=\"robots\" content=\"noindex, nofollow\">",
                ),
            ),
            (
                "old/index.html",
                &docusaurus_page(
                    "Redirecting",
                    None,
                    "<p>This page has moved to another place in the documentation of this site, follow the link.</p>",
                    "<meta http-equiv=\"refresh\" content=\"0; url=/docs/intro/\">",
                ),
            ),
            ("assets/style.css", "body {}"),
        ],
    );
    let site = dir.to_str().expect("utf-8");
    let (out, err, code) = domq(
        &[
            "llms-txt",
            site,
            "--base-url",
            "https://example.com/my-site",
            "--exclude",
            "blog/tags",
        ],
        "",
    );
    assert_eq!((out.as_str(), code), ("", 0), "{err}");
    assert!(
        err.contains("llms.txt") && err.contains("(5 pages)"),
        "{err}"
    );
    let index = std::fs::read_to_string(dir.join("llms.txt")).expect("llms.txt");
    assert_eq!(
        index,
        "# My Site\n\n\
         > Dinosaurs are cool\n\n\
         ## Pages\n\n\
         - [Hello from My Site](https://example.com/my-site/)\n\n\
         ## Blog\n\n\
         - [First Blog Post](https://example.com/my-site/blog/first-post/)\n\
         - [Welcome](https://example.com/my-site/blog/welcome/)\n\n\
         ## Docs\n\n\
         - [Tutorial Intro](https://example.com/my-site/docs/intro/): Let's discover Docusaurus in less than 5 minutes.\n\
         - [Create a Page](https://example.com/my-site/docs/tutorial/create-a-page/): Add Markdown or React files to src/pages.\n"
    );
    assert_eq!(llms_txt_entries(&index).len(), 5);
    let full = std::fs::read_to_string(dir.join("llms-full.txt")).expect("llms-full.txt");
    assert!(full.starts_with("# My Site\n\n> Dinosaurs are cool\n\n# My Site\n\nSource: https://example.com/my-site/\n\n"), "{full}");
    // The main content only, links absolute, in-page links and permalinks
    // as text.
    assert!(
        full.contains(
            "# Tutorial Intro\n\nSource: https://example.com/my-site/docs/intro/\n\n\
             Let's discover **Docusaurus in less than 5 minutes**, then \
             [create a page](https://example.com/my-site/docs/tutorial/create-a-page/) or read below.\n\n\
             ## Getting Started\n\n"
        ),
        "{full}"
    );
    for absent in [
        "Copyright",
        "Intro\n- ",
        "Page Not Found",
        "Search the",
        "has moved",
        "Tags",
    ] {
        assert!(!full.contains(absent), "{absent}: {full}");
    }

    // PAGE arguments choose and order the pages; --optional pages go last.
    let out_dir = dir.join("out");
    let (_, err, code) = domq(
        &[
            "llms-txt",
            site,
            "-o",
            out_dir.to_str().expect("utf-8"),
            "--title",
            "Dinos",
            "--description",
            "All about them",
            "--optional",
            "blog/**",
            "docs",
            "blog/welcome/index.html",
            "index.html",
        ],
        "",
    );
    assert_eq!(code, 0, "{err}");
    let index = std::fs::read_to_string(out_dir.join("llms.txt")).expect("llms.txt");
    assert_eq!(
        index,
        "# Dinos\n\n> All about them\n\n\
         ## Docs\n\n\
         - [Tutorial Intro](/docs/intro/): Let's discover Docusaurus in less than 5 minutes.\n\
         - [Create a Page](/docs/tutorial/create-a-page/): Add Markdown or React files to src/pages.\n\n\
         ## Pages\n\n\
         - [Hello from My Site](/): Dinosaurs are cool\n\n\
         ## Optional\n\n\
         - [Welcome](/blog/welcome/)\n"
    );
    // Without --base-url, links in the Markdown start with /.
    let full = std::fs::read_to_string(out_dir.join("llms-full.txt")).expect("llms-full.txt");
    assert!(
        full.contains("[create a page](/docs/tutorial/create-a-page/)"),
        "{full}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn llms_txt_for_an_mkdocs_build() {
    let dir = files_in(
        "llms-mkdocs",
        &[
            (
                "index.html",
                &mkdocs_page(
                    "MkDocs",
                    "<h1 id=\"welcome\">Welcome to MkDocs</h1><p>MkDocs is a fast, simple static site generator geared towards building project documentation from Markdown files.</p>",
                ),
            ),
            (
                "getting-started/index.html",
                &mkdocs_page(
                    "Getting Started - MkDocs",
                    "<h1 id=\"getting-started\">Getting Started with MkDocs<a class=\"headerlink\" href=\"#getting-started\">&para;</a></h1><p>An introductory tutorial: install MkDocs with pip, create a project and serve it while you write.</p>",
                ),
            ),
            (
                "user-guide/writing-your-docs/index.html",
                &mkdocs_page(
                    "Writing Your Docs - MkDocs",
                    "<h1>Writing your docs</h1><p>How to lay out and write your Markdown source files, with the configuration options that control the navigation.</p>",
                ),
            ),
            (
                "user-guide/configuration/index.html",
                &mkdocs_page(
                    "Configuration - MkDocs",
                    "<h1>Configuration</h1><p>A guide to all of the configuration options available in the mkdocs.yml file, with their defaults.</p>",
                ),
            ),
            (
                "404.html",
                &mkdocs_page("MkDocs", "<h1>404</h1><p>Page not found</p>"),
            ),
            ("sitemap.xml", "<urlset></urlset>"),
        ],
    );
    let site = dir.to_str().expect("utf-8");
    let (_, err, code) = domq(&["llms-txt", site, "-b", "https://www.mkdocs.org/"], "");
    assert_eq!(code, 0, "{err}");
    let index = std::fs::read_to_string(dir.join("llms.txt")).expect("llms.txt");
    // The same description on every page is the site's, not repeated.
    assert_eq!(
        index,
        "# MkDocs\n\n> Project documentation with Markdown.\n\n\
         ## Pages\n\n\
         - [Welcome to MkDocs](https://www.mkdocs.org/)\n\
         - [Getting Started](https://www.mkdocs.org/getting-started/)\n\n\
         ## User guide\n\n\
         - [Configuration](https://www.mkdocs.org/user-guide/configuration/)\n\
         - [Writing Your Docs](https://www.mkdocs.org/user-guide/writing-your-docs/)\n"
    );
    assert_eq!(llms_txt_entries(&index).len(), 4);
    let full = std::fs::read_to_string(dir.join("llms-full.txt")).expect("llms-full.txt");
    assert!(
        full.contains(
            "# Getting Started with MkDocs\n\nSource: https://www.mkdocs.org/getting-started/\n\nAn introductory"
        ),
        "{full}"
    );
    assert!(
        !full.contains("built with MkDocs") && !full.contains('¶'),
        "{full}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn llms_txt_errors() {
    let (_, err, code) = domq(&["llms-txt", "/no/such/site"], "");
    assert_eq!(code, 2);
    assert!(err.contains("/no/such/site: not a directory"), "{err}");
    let dir = files_in("llms-empty", &[("notes.txt", "x")]);
    let (_, err, code) = domq(&["llms-txt", dir.to_str().expect("utf-8")], "");
    assert_eq!(code, 2);
    assert!(
        err.contains("no .html or .htm files in") && err.contains("no pages to list"),
        "{err}"
    );
    assert!(!dir.join("llms.txt").exists());
    std::fs::remove_dir_all(&dir).ok();
}

// --- completions and man page ------------------------------------------------

/// The `--flag` words in a help text.
fn long_flags(help: &str) -> Vec<String> {
    let mut flags: Vec<String> = help
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|w| w.starts_with("--") && w.len() > 2)
        .map(String::from)
        .collect();
    flags.sort();
    flags.dedup();
    flags
}

/// A fresh scratch directory for one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("domq-cli-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[test]
fn completions_cover_every_flag_in_the_help() {
    let main = long_flags(&ok(&["--help"], ""));
    let lint = long_flags(&ok(&["lint", "--help"], ""));
    let diff = long_flags(&ok(&["diff", "--help"], ""));
    let llms = long_flags(&ok(&["llms-txt", "--help"], ""));
    assert!(main.len() > 20 && lint.len() >= 4, "{main:?} {lint:?}");
    assert_eq!(
        llms,
        [
            "--base-url",
            "--description",
            "--exclude",
            "--help",
            "--optional",
            "--output",
            "--title"
        ]
    );
    assert_eq!(
        diff,
        ["--brief", "--comments", "--encoding", "--help", "--json"]
    );
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = ok(&["completions", shell], "");
        for flag in main.iter().chain(&lint).chain(&diff).chain(&llms) {
            let spelled = match shell {
                "fish" => format!("-l {}", &flag[2..]),
                _ => flag.clone(),
            };
            assert!(script.contains(&spelled), "{shell}: {spelled}");
        }
        for word in [
            "lint",
            "diff",
            "llms-txt",
            "mcp",
            "completions",
            "man",
            "windows-1252",
            "reference",
        ] {
            assert!(script.contains(word), "{shell}: {word}");
        }
    }
    // Homebrew's generate_completions_from_executable asks for `pwsh`.
    assert_eq!(
        ok(&["completions", "pwsh"], ""),
        ok(&["completions", "powershell"], "")
    );
    for (args, message) in [
        (&["completions"][..], "domq completions needs a SHELL"),
        (
            &["completions", "zhs"],
            "unknown shell 'zhs' (domq completions supports bash, zsh, fish or powershell; did you mean 'zsh'?)",
        ),
        (&["completions", "bash", "zsh"], "unexpected argument 'zsh'"),
        (&["man", "domq"], "unexpected argument 'domq'"),
    ] {
        let err = usage_error(args, "");
        assert!(err.contains(message), "{args:?}: {err}");
    }
    assert!(ok(&["completions", "--help"], "").contains("domq completions SHELL"));
}

#[test]
fn bash_completion_completes() {
    let dir = scratch("bash");
    let script = dir.join("domq.bash");
    std::fs::write(&script, ok(&["completions", "bash"], "")).expect("write");
    let probe = r#"source "$DOMQ_COMPLETION_SCRIPT"
c() { COMP_WORDS=("$@"); COMP_CWORD=$((${#COMP_WORDS[@]} - 1)); COMPREPLY=(); _domq; echo "${COMPREPLY[*]}"; }
c domq --mar
c domq --encoding u
c domq --encoding = utf-16
c domq l
c domq -t --markdown-links r
c domq lint --fo
c domq lint --format j
c domq diff --b
c domq completions z
c domq mcp --h
c domq mcp --max-input-bytes 1M --max-d
c domq serve 8808 --allow
c domq -a h
"#;
    let out = Command::new("bash")
        .env("DOMQ_COMPLETION_SCRIPT", &script)
        .args(["-c", probe])
        .output();
    std::fs::remove_dir_all(&dir).ok();
    let Ok(out) = out else {
        return; // No bash here.
    };
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "--markdown --markdown-links --markdown-images --markdown-drop-data-uris \
         --markdown-headings --markdown-bullet --markdown-emphasis --markdown-fence \
         --markdown-keep --markdown-skip\n\
         utf-8 utf-16le utf-16be\n\
         utf-16le utf-16be\n\
         lint llms-txt\n\
         reference\n\
         --format\n\
         json\n\
         --brief\n\
         zsh\n\
         --http --help\n\
         --max-depth\n\
         --allow-read\n\
         \n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn completion_scripts_parse() {
    let dir = scratch("shells");
    // Each shell's own syntax check, where that shell is installed.
    for (shell, file, check) in [
        ("zsh", "_domq", &["zsh", "-n"][..]),
        ("fish", "domq.fish", &["fish", "--no-execute"]),
        ("bash", "domq.bash", &["bash", "-n"]),
    ] {
        let path = dir.join(file);
        std::fs::write(&path, ok(&["completions", shell], "")).expect("write");
        let Ok(out) = Command::new(check[0]).args(&check[1..]).arg(&path).output() else {
            continue;
        };
        assert!(
            out.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let path = dir.join("domq.ps1");
    std::fs::write(&path, ok(&["completions", "powershell"], "")).expect("write");
    let parse = "$e = $null; $null = [System.Management.Automation.Language.Parser]::ParseFile($env:DOMQ_COMPLETION_SCRIPT, [ref]$null, [ref]$e); if ($e) { $e | ForEach-Object { $_.ToString() }; exit 1 }";
    let out = Command::new("pwsh")
        .env("DOMQ_COMPLETION_SCRIPT", &path)
        .args(["-NoProfile", "-NonInteractive", "-Command", parse])
        .output();
    std::fs::remove_dir_all(&dir).ok();
    if let Ok(out) = out {
        assert!(
            out.status.success(),
            "powershell: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn man_page_is_the_help_in_roff() {
    let page = ok(&["man"], "");
    assert!(page.contains("\n.TH DOMQ 1 \"\" \"domq "), "{page}");
    for flag in long_flags(&ok(&["--help"], ""))
        .into_iter()
        .chain(long_flags(&ok(&["lint", "--help"], "")))
        .chain(long_flags(&ok(&["diff", "--help"], "")))
        .chain(long_flags(&ok(&["llms-txt", "--help"], "")))
    {
        let roff = flag.replace('-', "\\-");
        assert!(page.contains(&roff), "{roff}");
    }
    for section in [
        "SYNOPSIS",
        "EXAMPLES",
        "EXIT CODES",
        "DOMQ LINT",
        "DOMQ DIFF",
        "DOMQ LLMS\\-TXT",
        "DOMQ MCP",
    ] {
        assert!(page.contains(&format!(".SH \"{section}\"")), "{section}");
    }
    assert!(ok(&["man", "--help"], "").contains("domq man"));
}

#[test]
fn llm_main_keeps_detected_base_and_mcp_frontmatter_empty_match() {
    let page = "<head><title>Guide</title><base href='https://example.com/guide'></head>\
                <body><nav><a href='/'>Home</a></nav><article>\
                <h1>Guide</h1><p>This guide explains how to configure the parser, set up the \
                selectors, and extract clean Markdown without boilerplate. Read <a href='#details'>details</a>.</p>\
                </article></body>";
    assert_eq!(
        ok(&["--llm", "-B", "--main"], page),
        "# Guide\n\nThis guide explains how to configure the parser, set up the selectors, and extract clean Markdown without boilerplate. Read details.\n"
    );

    // MCP `markdown` with `main=true` keeps the detected base under `preset="llm"`.
    let req_llm = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"markdown","arguments":{{"html":{},"main":true,"preset":"llm"}}}}}}"#,
        json(page)
    );
    let resp_llm = ok(&["mcp"], &(req_llm + "\n"));
    assert!(resp_llm.contains("Read details."), "{resp_llm}");

    // MCP `markdown` with `frontmatter=true` and an empty selector match keeps frontmatter in structuredContent.
    let req_fm = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"markdown","arguments":{{"html":{},"selector":"video","frontmatter":true}}}}}}"#,
        json(page)
    );
    let resp_fm = ok(&["mcp"], &(req_fm + "\n"));
    assert!(resp_fm.contains("title: \\\"Guide\\\""), "{resp_fm}");
    assert!(
        resp_fm.contains("No elements match the selector."),
        "{resp_fm}"
    );

    // Lint ignores <base href> inside <template> and escapes newlines in missing-anchor.
    let (out, _, code) = domq(
        &["lint", "-q"],
        "<template><base href='/other/'></template><a href='#go\nnow'>Go</a>",
    );
    assert_eq!(code, 1);
    assert!(out.contains("missing-anchor"), "{out}");
    assert!(out.contains(r##""#go\nnow""##), "{out}");
}
