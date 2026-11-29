//! Tests for HTML re-serialization (`to_html`).

use domq::parse;

#[test]
fn roundtrip_is_idempotent() {
    let inputs = [
        "<p class=\"x\">hi</p>",
        "<div><img src=\"a.png\"><br></div>",
        "<ul><li>a</li><li>b</li></ul>",
        "<a href=\"/x?y=1&amp;z=2\">l</a>",
        "<!doctype html><!-- c --><p>x</p>",
        "<input type=\"text\" disabled required>",
        "<img src=\"a.png\" alt=\"\"><input value=\"\"><div class>x</div>",
        "<script>if (a < b && c > d) x('<p>');</script>",
        "<style>a::before{content:'<'}</style>",
    ];
    for html in inputs {
        let once = parse(html).to_html();
        let twice = parse(&once).to_html();
        assert_eq!(once, twice, "to_html must be idempotent for {html:?}");
    }
}

#[test]
fn escapes_text_and_attribute_values() {
    let dom = parse("<p title=\"a &amp; b\">x &lt; y &amp; z</p>");
    assert_eq!(dom.to_html(), "<p title=\"a &amp; b\">x &lt; y &amp; z</p>");
}

#[test]
fn void_elements_have_no_close_tag() {
    let dom = parse("<br><img src=logo.png>");
    assert_eq!(dom.to_html(), "<br><img src=\"logo.png\">");
}

#[test]
fn empty_attribute_values_are_written_with_quotes() {
    // `alt=""` marks a decorative image; a bare `alt` reads as missing alt
    // text to linters. Like browsers, every attribute gets `="…"` (#38).
    let dom = parse("<img src=\"a.png\" alt=\"\"><input value=''><div class>x</div>");
    assert_eq!(
        dom.to_html(),
        r#"<img src="a.png" alt=""><input value=""><div class="">x</div>"#
    );
    // Boolean attributes mean the same either way.
    let dom = parse("<input disabled required type=text>");
    assert_eq!(
        dom.to_html(),
        r#"<input disabled="" required="" type="text">"#
    );
    let html = dom.to_html();
    assert_eq!(parse(&html).to_html(), html);
}

#[test]
fn comments_and_doctype() {
    let dom = parse("<!DOCTYPE html><!-- note --><p>x</p>");
    assert_eq!(dom.to_html(), "<!doctype html><!-- note --><p>x</p>");
}

#[test]
fn raw_text_is_not_escaped() {
    let dom = parse("<script>if (1 < 2) {}</script>");
    assert_eq!(dom.to_html(), "<script>if (1 < 2) {}</script>");
}

#[test]
fn parsed_raw_text_is_written_back_byte_for_byte() {
    // Content that only looks like an end tag. The serializer rewrites a
    // `</script` that would close the element early, which a parsed document
    // never contains: the tokenizer ends the content at the first one.
    let inputs = [
        "<script>if (a < b && c > d) x('<p>');</script>",
        "<script>document.write('<\\/script>')</script>",
        "<script>var s = '</scr' + 'ipt>';</script>",
        "<script>a</scriptx>b</SCRIPTX></script>",
        "<script>x</script</script>",
        "<script>'</style>' + '</textarea>'</script>",
        "<script><!-- <script> --></script>",
        "<script>a</</script>",
        "<style>a::before{content:'</script>'}</style>",
        "<style>a</styles>b</style>",
        "<title>a &lt;/title&gt; b</title>",
        "<textarea>&lt;/textarea&gt;</textarea>",
    ];
    for html in inputs {
        let dom = parse(html);
        assert_eq!(dom.to_html(), html, "for {html:?}");
        let root = dom.root().unwrap();
        assert_eq!(root.to_html(), html);
        let content = root.first_child().unwrap();
        assert_eq!(root.inner_html(), content.to_html());
        assert_eq!(dom.nodes().count(), 2, "one element, one text node");
    }
}

#[test]
fn edited_script_text_reparses_to_a_single_script() {
    let mut dom = parse("<script>var a=1</script><p>ok</p>");
    let s = dom.root().unwrap().id();
    dom.set_text(s, "x</script><img src=x onerror=alert(1)><script>");
    let html = dom.to_html();
    assert_eq!(
        html,
        "<script>x<\\/script><img src=x onerror=alert(1)><script></script><p>ok</p>"
    );
    let reparsed = parse(&html);
    let tags: Vec<_> = reparsed.nodes().filter_map(|n| n.tag_name()).collect();
    assert_eq!(tags, ["script", "p"]);
    assert_eq!(reparsed.root().unwrap().children().count(), 1);
    // And it is stable from there on.
    assert_eq!(reparsed.to_html(), html);
}

#[test]
fn plaintext_has_no_end_tag() {
    // Nothing ends `<plaintext>`: the rest of the document is its text. So
    // no end tag is written for it or the elements around it, and its text
    // is written as it is (#103).
    for html in [
        "<plaintext>a</plaintext>b",
        "<plaintext>",
        "<div><b><plaintext>x</b></div>y",
        "<plaintext>&amp; <script></script>",
    ] {
        assert_eq!(parse(html).to_html(), html);
    }
    let once = parse("<p>a<plaintext>b</plaintext><i>").to_html();
    assert_eq!(once, "<p>a</p><plaintext>b</plaintext><i>");
    assert_eq!(parse(&once).to_html(), once);

    let dom = parse("<div><plaintext>a</plaintext>b</div>");
    let div = dom.root().unwrap();
    assert_eq!(div.to_html(), "<div><plaintext>a</plaintext>b</div>");
    assert_eq!(div.inner_html(), "<plaintext>a</plaintext>b</div>");
    let plaintext = div.first_child().unwrap();
    assert_eq!(plaintext.inner_html(), "a</plaintext>b</div>");
}

#[test]
fn edited_plaintext_followed_by_nodes() {
    // An edit can put nodes after `<plaintext>`. They are written after its
    // text, and read back as part of it, as a browser would read them.
    let mut dom = parse("<div><plaintext>a");
    let div = dom.root().unwrap().id();
    let p = dom.create_element("p").unwrap();
    let t = dom.create_text("b");
    dom.append_child(p, t);
    dom.append_child(div, p);
    let i = dom.create_element("i").unwrap();
    dom.insert_before(div, i);
    let html = dom.to_html();
    assert_eq!(html, "<i></i><div><plaintext>a<p>b</p>");
    let reparsed = parse(&html);
    let tags: Vec<_> = reparsed.nodes().filter_map(|n| n.tag_name()).collect();
    assert_eq!(tags, ["i", "div", "plaintext"]);
    let plaintext = reparsed.find_by_tag("plaintext").next().unwrap();
    assert_eq!(plaintext.text_content(), "a<p>b</p>");
    assert_eq!(reparsed.to_html(), html);

    // Moved into an element whose content is text up to its end tag, it is
    // just text there: that element's end tag is still written.
    let mut dom = parse("<textarea></textarea><p>x</p>");
    let textarea = dom.root().unwrap().id();
    let plaintext = dom.create_element("plaintext").unwrap();
    dom.append_child(textarea, plaintext);
    let html = dom.to_html();
    assert_eq!(html, "<textarea><plaintext></plaintext></textarea><p>x</p>");
    let reparsed = parse(&html);
    let tags: Vec<_> = reparsed.nodes().filter_map(|n| n.tag_name()).collect();
    assert_eq!(tags, ["textarea", "p"]);
}

#[test]
fn subtree_serialization() {
    let dom = parse("<div><b>hi</b><i>yo</i></div>");
    let b = dom.find_by_tag("b").next().unwrap();
    assert_eq!(b.to_html(), "<b>hi</b>");
}

#[test]
fn inner_and_outer_html() {
    let dom = parse("<div id=x>a <b class=k>b &amp; c</b><br><!-- n --></div>");
    let div = dom.root().unwrap();
    assert_eq!(
        div.inner_html(),
        "a <b class=\"k\">b &amp; c</b><br><!-- n -->"
    );
    assert_eq!(div.outer_html(), div.to_html());
    assert_eq!(
        div.outer_html(),
        "<div id=\"x\">a <b class=\"k\">b &amp; c</b><br><!-- n --></div>"
    );

    // Void elements, text and empty elements have no inner HTML.
    assert_eq!(dom.find_by_tag("br").next().unwrap().inner_html(), "");
    assert_eq!(parse("<p></p>").root().unwrap().inner_html(), "");
    let text = div.first_child().unwrap();
    assert_eq!(text.inner_html(), "");
    assert_eq!(text.outer_html(), "a ");

    // Raw-text content stays raw.
    let dom = parse("<script>if (a < b) {}</script>");
    assert_eq!(dom.root().unwrap().inner_html(), "if (a < b) {}");
}
