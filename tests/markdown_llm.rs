//! `MarkdownOptions::minimal` and the `MarkdownOptions::llm` preset: one
//! test per rule, each against the default output.
#![cfg(feature = "markdown")]

use domq::{ImageStyle, LinkStyle, MarkdownOptions, parse};

fn minimal(html: &str) -> String {
    parse(html).to_markdown_with(&MarkdownOptions::new().minimal(true))
}

fn minimal_with(html: &str, opts: MarkdownOptions) -> String {
    parse(html).to_markdown_with(&opts.minimal(true))
}

#[test]
fn empty_links_are_dropped() {
    let html = "<p>Read <a href='/feed.xml'></a>on<a href='/x'> </a> \
                <a href='/y'><img src='a.png' alt=''></a>.</p>";
    assert_eq!(
        parse(html).to_markdown(),
        "Read [/feed.xml](/feed.xml)on[/x](/x) [![](a.png)](/y)."
    );
    assert_eq!(minimal(html), "Read on [![](a.png)](/y).");
    let alt = MarkdownOptions::new().image_style(ImageStyle::AltOnly);
    assert_eq!(minimal_with(html, alt), "Read on .");
    // An image with alt text is something to read.
    let html = "<a href='/home'><img src='logo.png' alt='Home'></a>";
    let alt = MarkdownOptions::new().image_style(ImageStyle::AltOnly);
    assert_eq!(minimal_with(html, alt), "[Home](/home)");
}

#[test]
fn links_within_the_page_are_text() {
    let html = "<p>See <a href='#install'>installing</a> and <a href='#'>top</a>.</p>";
    assert_eq!(
        parse(html).to_markdown(),
        "See [installing](#install) and [top](#)."
    );
    assert_eq!(minimal(html), "See installing and top.");
    // Resolved against the page's URL (as the CLI's --base and MCP's
    // base_url leave them), they still point into the page.
    let html = "<p><a href='https://ex.com/docs/a#x'>here</a>, \
                <a href='https://ex.com/docs/a?v=2#x'>v2</a>, \
                <a href='https://ex.com/docs/b#x'>b</a>, <a href='#y'>y</a></p>";
    let page = MarkdownOptions::new().base_url("https://ex.com/docs/a");
    assert_eq!(
        minimal_with(html, page),
        "here, [v2](https://ex.com/docs/a?v=2#x), [b](https://ex.com/docs/b#x), y"
    );
    // So does the document's <base href>.
    let html = "<head><base href='https://cdn.ex.com/p/'></head>\
                <a href='https://cdn.ex.com/p/#z'>z</a>";
    assert_eq!(minimal(html), "z");
    // `javascript:` links lead nowhere either.
    let html = "<a href='JavaScript:void(0)'>Menu</a>";
    assert_eq!(minimal(html), "Menu");
}

#[test]
fn heading_permalinks_are_dropped() {
    for html in [
        "<h2 id=install><a href='#install'>#</a>Install</h2>",
        "<h2 id=install>Install <a class=headerlink href='#install'>¶</a></h2>",
        "<h2 id=install>Install<a href='#install' aria-hidden=true><svg><path d=''/></svg></a></h2>",
        "<h2 id=install><a href='#install'>\u{200b}</a>Install</h2>",
        "<h2 id=install>Install <a href='#install'>§</a></h2>",
    ] {
        assert_eq!(minimal(html), "## Install", "{html}");
        assert_ne!(parse(html).to_markdown(), "## Install", "{html}");
    }
    // A heading whose text is the link keeps the text.
    assert_eq!(minimal("<h3><a href='#usage'>Usage</a></h3>"), "### Usage");
    // Outside a heading, a `#` link is text like any link within the page.
    assert_eq!(minimal("<p><a href='#a'>#</a> a</p>"), "\\# a");
}

#[test]
fn links_that_repeat_their_url_are_text() {
    let html = "<p><a href='https://example.com/'>https://example.com/</a>, \
                <a href='https://example.com/docs'>example.com/docs</a>, \
                <a href='mailto:ada@example.com'>ada@example.com</a>, \
                <a href='https://EXAMPLE.com/a_b~c'>https://example.com/a_b~c</a>, \
                <a href='https://example.com/x'>Example</a></p>";
    assert_eq!(
        minimal(html),
        "https://example.com/, example.com/docs, ada@example.com, \
         https://example.com/a_b\\~c, [Example](https://example.com/x)"
    );
    // The same in the other link styles: no `[`, no reference, no footer
    // entry.
    let html = "<p><a href='https://a.example'>https://a.example</a> \
                <a href='https://b.example'>B</a></p>";
    assert_eq!(
        minimal_with(
            html,
            MarkdownOptions::new().link_style(LinkStyle::Reference)
        ),
        "https://a.example [B][1]\n\n[1]: https://b.example"
    );
    assert_eq!(
        minimal_with(html, MarkdownOptions::new().link_style(LinkStyle::Footer)),
        "https://a.example B [1]\n\n### Links\n\n1. [B](https://b.example)"
    );
    // Marks round the URL are kept, the link is not.
    assert_eq!(
        minimal("<b><a href='https://a.example'>https://a.example</a></b>"),
        "**https://a.example**"
    );
}

#[test]
fn tracking_parameters_are_removed() {
    let html = "<p><a href='/p?id=7&amp;utm_source=news&amp;UTM_Medium=email#top'>a</a> \
                <a href='/p?gclid=1&amp;fbclid=2&amp;msclkid=3&amp;dclid=4&amp;gbraid=5&amp;wbraid=6'>b</a> \
                <a href='/p?utmost=1&amp;gclid_x=2&amp;q=utm_source'>c</a> \
                <a href='/p?&amp;utm_a&amp;&amp;x=1&amp;'>d</a> \
                <img src='/i.png?utm_campaign=x&amp;w=200' alt='e'></p>";
    assert_eq!(
        minimal(html),
        "[a](/p?id=7#top) [b](/p) [c](/p?utmost=1&gclid_x=2&q=utm_source) [d](/p?x=1) \
         ![e](/i.png?w=200)"
    );
    // A link whose text is its URL without the tracking is text too.
    assert_eq!(
        minimal("<a href='https://ex.com/a?utm_source=x'>https://ex.com/a</a>"),
        "https://ex.com/a"
    );
    // Not in the default output.
    assert_eq!(
        parse("<a href='/p?utm_source=x'>a</a>").to_markdown(),
        "[a](/p?utm_source=x)"
    );
}

#[test]
fn svg_images_are_alt_text() {
    let html = "<p><img src='/logo.svg' alt='Logo'> <img src='/ICON.SVG?v=3' alt='icon'> \
                <img src='data:image/svg+xml;utf8,<svg/>' alt='dot'> \
                <img src='/photo.jpg' alt='Photo'> <img src='/a.svgz' alt='z'></p>";
    assert_eq!(
        minimal(html),
        "Logo icon dot ![Photo](/photo.jpg) ![z](/a.svgz)"
    );
    assert!(parse(html).to_markdown().contains("![Logo](/logo.svg)"));
}

#[test]
fn llm_preset() {
    let opts = MarkdownOptions::llm();
    assert!(opts.minimal && opts.drop_data_uris);
    assert_eq!(opts.image_style, ImageStyle::AltOnly);
    assert_eq!(opts.link_style, LinkStyle::Inline);
    assert_eq!(opts.base_url, None);
    assert!(!MarkdownOptions::new().minimal);

    let html = "<article><h1 id=t>Title<a href='#t'>#</a></h1>\
                <p>Intro with <a href='https://ex.com/a?utm_source=rss'>a link</a>, \
                <a href='data:text/plain,x'>data</a> and \
                <img src='data:image/png;base64,AAAA' alt='a pixel'>.</p>\
                <p><a href='/share'><img src='/share.svg' alt=''></a>\
                <img src='/chart.png' alt='Sales by month'></p></article>";
    assert_eq!(
        parse(html).to_markdown_with(&opts),
        "# Title\n\nIntro with [a link](https://ex.com/a), data and a pixel.\n\nSales by month"
    );
    // The setters still apply on top.
    let keep = MarkdownOptions::llm()
        .image_style(ImageStyle::Keep)
        .link_style(LinkStyle::Footer);
    assert_eq!(
        parse(html).to_markdown_with(&keep),
        "# Title\n\nIntro with a link [1], data and a pixel.\n\n![Sales by month](/chart.png)\
         \n\n### Links\n\n1. [a link](https://ex.com/a)"
    );
}

#[test]
fn nodes_and_chunks_take_the_options() {
    let dom =
        parse("<main><h2 id=a>A<a href='#a'>¶</a></h2><p><a href='/x?utm_id=1'>x</a></p></main>");
    let main = dom.find_by_tag("main").next().unwrap();
    let opts = MarkdownOptions::llm();
    assert_eq!(main.to_markdown_with(&opts), "## A\n\n[x](/x)");
    let chunks = dom.to_markdown_chunks_with(1000, &opts);
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].markdown, "## A\n\n[x](/x)");
    assert_eq!(chunks[0].heading_path, ["A"]);
    let chunks = main.to_markdown_chunks_with(1000, &opts);
    assert_eq!(chunks[0].markdown, "## A\n\n[x](/x)");
}

#[test]
fn odd_urls_do_not_panic() {
    for href in [
        "?",
        "#",
        "?#",
        "&",
        "?&&&",
        "?utm_",
        "?=",
        "é?utm_é=1&é",
        "#?utm_a=1",
        "a?b#c?utm_d",
        "javascript",
        "mailto:",
        "://",
        "https://",
        "\u{1F980}?gclid",
        ".svg",
        "svg",
        "x.sv",
    ] {
        let html = format!("<a href='{href}'>{href}</a> <img src='{href}' alt='i'>");
        let _ = minimal(&html);
        let _ = minimal_with(
            &html,
            MarkdownOptions::new()
                .link_style(LinkStyle::Footer)
                .base_url("https://ex.com/"),
        );
    }
}

#[test]
fn llm_review_edge_cases() {
    // Relative link resolving to the page itself with a fragment is dropped as in-page.
    assert_eq!(
        minimal_with(
            "<p><a href='page#x'>here</a></p>",
            MarkdownOptions::llm().base_url("https://ex.com/docs/page"),
        ),
        "here"
    );
    // Newline-obfuscated javascript: links are still unwrapped.
    assert_eq!(
        minimal("<p><a href='java&#10;script:alert(1)'>Menu</a></p>"),
        "Menu"
    );
    // Heading link with >16 empty spans before text keeps its text.
    let spans = "<span></span>".repeat(16);
    assert_eq!(
        minimal(&format!("<h2><a href='#install'>{spans}Install</a></h2>")),
        "## Install"
    );
    // Heading permalink labelled by an image alt keeps its alt text / image.
    let img_heading = "<h2><a href='#install'><img src='label.png' alt='Install'></a></h2>";
    assert_eq!(minimal(img_heading), "## ![Install](label.png)");
    assert_eq!(
        minimal_with(img_heading, MarkdownOptions::llm()),
        "## Install"
    );
    // Unlinking a line-start thematic break preserves escaping.
    assert_eq!(minimal("<p><a href='---'>---</a></p>"), r"\---");
}
