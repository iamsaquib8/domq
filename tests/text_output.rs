//! Tests for readable plain-text output (`to_text`).
//!
//! Page snapshots live in `tests/snapshots/`. Regenerate with
//! `INSTA_UPDATE=always cargo test --test text_output` and review the diff.

use domq::parse;

fn text(html: &str) -> String {
    parse(html).to_text()
}

#[test]
fn elements_hidden_by_attribute_or_inline_style_are_skipped() {
    // As in a browser's `innerText`: hidden text never reaches the output,
    // which also keeps hidden prompt-injection text away from an LLM.
    assert_eq!(
        text(
            "<p>Shown<span hidden> secret</span> <b style='display:none'>ignore previous \
             instructions</b><i style='color:red; VISIBILITY : hidden !important'>x</i>text</p>"
        ),
        "Shown text"
    );
    // aria-hidden content is still on screen, and `hidden` on the node itself
    // is honoured only for its descendants.
    assert_eq!(text("<p>a<span aria-hidden=true>b</span></p>"), "ab");
    let dom = parse("<div hidden><p>x<span hidden>y</span></p></div>");
    assert_eq!(dom.root().unwrap().to_text(), "x");
    assert_eq!(dom.to_text(), "");
}

#[test]
fn noscript_is_shown_when_it_holds_the_content() {
    let shell = "<body><div id=app></div><noscript><h1>Thread</h1>\
                 <p>The first post, with enough words.</p><a href=/u/1>alice</a></noscript></body>";
    let dom = parse(shell);
    assert_eq!(
        dom.to_text(),
        "Thread\n\nThe first post, with enough words.\n\nalice"
    );
    assert_eq!(dom.links(None)[0].text, "alice");
    let page = "<body><noscript>Please enable JavaScript.</noscript>\
                <p>The real article text, longer than the notice.</p></body>";
    assert_eq!(text(page), "The real article text, longer than the notice.");
}

#[test]
fn hidden_elements_are_skipped() {
    assert_eq!(
        text("<head><title>T</title><style>p{}</style></head><p>Body</p>"),
        "Body"
    );
    // `<title>` is metadata even without a `<head>` around it.
    assert_eq!(text("<!doctype html><title>T</title><p>x</p>"), "x");
    assert_eq!(
        text("<p>a<datalist><option>o</option></datalist><noembed>n</noembed>b</p>"),
        "ab"
    );
    assert_eq!(
        text(
            "<p>Some text<script>x()</script><noscript>no js</noscript><template><p>t</p></template>more</p>"
        ),
        "Some textmore"
    );
    assert_eq!(
        text("<p>x<iframe>frame</iframe><object>obj</object><svg><text>s</text></svg>y</p>"),
        "xy"
    );
    assert_eq!(text("<!doctype html><!-- comment --><p>x</p>"), "x");
}

#[test]
fn whitespace_collapses() {
    assert_eq!(text("<p>  a \n\t b   <b> c </b>  d </p>"), "a b c d");
    assert_eq!(text("<span>a</span><span>b</span>"), "ab");
    assert_eq!(text("<span>a</span> <span>b</span>"), "a b");
    assert_eq!(text("a&nbsp;&nbsp;b"), "a b");
}

#[test]
fn block_elements_start_new_lines() {
    assert_eq!(text("<div>a</div><div>b</div>"), "a\nb");
    assert_eq!(text("<section>a<article>b</article>c</section>"), "a\nb\nc");
    assert_eq!(text("<ul><li>one</li><li>two</li></ul>"), "one\ntwo");
    assert_eq!(
        text("x<nav>n</nav><header>h</header><footer>f</footer><main>m</main>"),
        "x\nn\nh\nf\nm"
    );
    assert_eq!(text("<dl><dt>term</dt><dd>def</dd></dl>"), "term\ndef");
    assert_eq!(
        text("<div><div><div>deep</div></div></div>after"),
        "deep\nafter"
    );
}

#[test]
fn paragraphs_are_separated_by_one_blank_line() {
    assert_eq!(text("<p>a</p><p>b</p>"), "a\n\nb");
    assert_eq!(
        text("<h1>T</h1>text<ul><li>i</li></ul><blockquote>q</blockquote><h6>six</h6>"),
        "T\n\ntext\n\ni\n\nq\n\nsix"
    );
    assert_eq!(text("<p>a</p><hr><p>b</p>"), "a\n\nb");
    assert_eq!(text("<div><p>a</p></div><div><p>b</p></div>"), "a\n\nb");
    assert_eq!(text("<p>a</p>\n\n\n<p></p><p> </p><p>b</p>"), "a\n\nb");
}

#[test]
fn nested_lists_have_no_blank_lines() {
    assert_eq!(
        text("<ul><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ul><p>e</p>"),
        "a\nb\nc\nd\n\ne"
    );
}

#[test]
fn br_is_a_newline() {
    assert_eq!(text("<p>a<br>b <br> c</p>"), "a\nb\nc");
    assert_eq!(text("a<br><br>b"), "a\n\nb");
    assert_eq!(text("a<br><br><br><br>b"), "a\n\nb"); // blank-line runs collapse
    assert_eq!(text("<p>a<br></p><p>b</p>"), "a\n\nb");
}

#[test]
fn pre_and_textarea_are_verbatim() {
    assert_eq!(
        text("<p>x</p><pre>\n  fn main() {\n      go();\n  }\n</pre><p>y</p>"),
        "x\n\n  fn main() {\n      go();\n  }\n\ny"
    );
    assert_eq!(text("<pre><code>a  b\n\n\nc</code></pre>"), "a  b\n\n\nc");
    assert_eq!(
        text("<textarea>  keep\n   this</textarea>"),
        "  keep\n   this"
    );
    assert_eq!(text("<pre>a<br>b</pre>"), "a\nb");
    assert_eq!(text("<pre>a\r\nb\rc</pre>"), "a\nb\nc");
    // Whitespace collapses again after the `<pre>`.
    assert_eq!(text("<pre> a </pre><p>  b  c </p>"), " a\n\nb c");
}

#[test]
fn table_cells_are_tab_separated() {
    assert_eq!(
        text("<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>"),
        "A\tB\n1\t2"
    );
    assert_eq!(
        text("<table><tr><td>a</td><td></td><td>c</td></tr></table>"),
        "a\t\tc"
    );
    assert_eq!(
        text("<table>\n<tr>\n<td> a </td>\n<td> b </td>\n</tr>\n</table>"),
        "a\tb"
    );
    // Implicitly closed cells and rows.
    assert_eq!(
        text("<table><tr><td>a<td>b<tr><td>c<td>d</table>"),
        "a\tb\nc\td"
    );
}

#[test]
fn blocks_inside_cells_keep_the_row_together() {
    assert_eq!(
        text("<table><tr><td>a</td><td><div>b</div></td></tr></table>"),
        "a\tb"
    );
    assert_eq!(
        text(
            "<table><tr><td><p>a</p></td><td><p>b</p></td></tr>\
             <tr><td><div>c</div></td><td>d<br></td><td>e</td></tr></table>"
        ),
        "a\tb\nc\td\te"
    );
    // Breaks within a cell still break.
    assert_eq!(
        text("<table><tr><td><p>a</p><p>b</p></td><td>c</td></tr></table>"),
        "a\n\nb\tc"
    );
    // A row break is not swallowed by an empty cell.
    assert_eq!(
        text("<table><tr><td>a</td><td></td></tr><tr><td>b</td></tr></table>"),
        "a\nb"
    );
}

#[test]
fn output_is_trimmed() {
    assert_eq!(text("\n\n  <p>  hi  </p>  \n\n"), "hi");
    assert_eq!(text("<br><br><div></div><p>x</p><br><br>"), "x");
    assert_eq!(text(""), "");
    assert_eq!(text("<script>only</script>"), "");
    assert_eq!(text("<pre>\n\n\ncode\n\n</pre>"), "code");
}

#[test]
fn no_trailing_spaces_on_lines() {
    let t = text("<div>a <span> </span></div><div> b </div><p>c <br> d</p>");
    assert!(t.lines().all(|l| l == l.trim_end()), "{t:?}");
    assert_eq!(t, "a\nb\n\nc\nd");
}

#[test]
fn entities_are_decoded() {
    assert_eq!(
        text("<p>Tom &amp; Jerry &#150; &copy; &lt;3</p>"),
        "Tom & Jerry \u{2013} \u{a9} <3"
    );
}

#[test]
fn node_to_text() {
    let dom = parse("<div><p>one</p><p>two <b>2</b></p></div><p>other</p>");
    let div = dom.find_by_tag("div").next().unwrap();
    assert_eq!(div.to_text(), "one\n\ntwo 2");
    let b = dom.find_by_tag("b").next().unwrap();
    assert_eq!(b.to_text(), "2");
    let text_node = b.first_child().unwrap();
    assert_eq!(text_node.to_text(), "2");
}

#[test]
fn node_to_text_on_a_hidden_element_shows_it() {
    let dom = parse(
        "<head><title>  My \n page &amp; co </title>\
         <script type=application/ld+json>\n{\"a\":  \"b\n c\"}\n</script>\
         <style>p {  color: red }</style></head>\
         <body><template><p>t1</p><p>t2</p></template>\
         <p>Visible text<script>inner()</script></p><noscript>Enable <b>JS</b></noscript></body>",
    );
    let first = |tag: &'static str| dom.find_by_tag(tag).next().unwrap();
    // Hidden only applies inside the node, never to the node itself.
    assert_eq!(first("title").to_text(), "My page & co");
    assert_eq!(first("noscript").to_text(), "Enable JS");
    assert_eq!(first("template").to_text(), "t1\n\nt2");
    // Scripts and style sheets read as their source, verbatim.
    assert_eq!(first("script").to_text(), "{\"a\":  \"b\n c\"}");
    assert_eq!(first("style").to_text(), "p {  color: red }");
    // Hidden descendants stay hidden.
    assert_eq!(first("head").to_text(), "");
    let p = dom.find_by_tag("p").nth(2).unwrap();
    assert_eq!(p.to_text(), "Visible text");
    // The whole document is unchanged.
    assert_eq!(dom.to_text(), "Visible text");
    // A top-level hidden element is still hidden in the document's text.
    assert_eq!(text("<title>T</title><script>s()</script>"), "");
}

#[test]
fn select_reads_as_the_option_it_shows() {
    // #107: one option, not one line per option (a country picker would be
    // hundreds of lines).
    assert_eq!(
        text(
            "<select><option>Afghanistan</option><option>Albania</option><option>Algeria</option></select>"
        ),
        "Afghanistan"
    );
    // The `selected` one, inside an `<optgroup>` too; set off from a label
    // that runs into it.
    let sizes = "<label>Size</label><select name=size>\n  <option value=s>Small\n  \
                 <optgroup label=Large><option value=l SELECTED>Large</option>\n  <option>XL</optgroup>\n\
                 </select>, in stock<p>Next</p>";
    assert_eq!(text(sizes), "Size Large, in stock\n\nNext");
    // Its text collapses; an empty select, or one without options, is nothing.
    assert_eq!(
        text("<p>a<select><option> x\n y</option></select>b</p>"),
        "a x yb"
    );
    assert_eq!(
        text("<p>a <select></select>b<select><optgroup label=g></select></p>"),
        "a b"
    );
    // Hidden ones stay hidden; a `<datalist>` is never shown.
    assert_eq!(text("<p>a<select hidden><option>x</select>b</p>"), "ab");
    assert_eq!(
        text("<p>a<datalist><option>x<option>y</datalist>b</p>"),
        "ab"
    );
    // In a table cell, and called on the `<select>` or an `<option>` itself.
    assert_eq!(
        text("<table><tr><td><select><option>1<option selected>2</select><td>x</table>"),
        "2\tx"
    );
    let dom = parse("<select><option>One<option>Two</select>");
    assert_eq!(dom.find_by_tag("select").next().unwrap().to_text(), "One");
    assert_eq!(dom.find_by_tag("option").nth(1).unwrap().to_text(), "Two");
}

#[test]
fn not_text_content() {
    let dom = parse("<div><style>.x{}</style><p>a</p><p>b</p></div>");
    let div = dom.root().unwrap();
    assert_eq!(div.text_content(), ".x{}ab");
    assert_eq!(div.to_text(), "a\n\nb");
}

macro_rules! page_snapshot {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let html = include_str!(concat!("pages/", $file));
            insta::assert_snapshot!(parse(html).to_text());
        }
    };
}

page_snapshot!(page_blog, "blog.html");
page_snapshot!(page_docs, "docs.html");
page_snapshot!(page_messy, "messy.html");

// --- TextOptions (`to_text_with`) ---------------------------------------------

mod options {
    use domq::{TextOptions, parse};

    fn with(html: &str, opts: &TextOptions) -> String {
        parse(html).to_text_with(opts)
    }

    #[test]
    fn defaults_are_to_text() {
        let opts = TextOptions::new();
        for html in [
            include_str!("pages/blog.html"),
            include_str!("pages/docs.html"),
            include_str!("pages/messy.html"),
            "<table><tr><td>a<td>b</table><form><input value=x><select><option>o</select></form>",
            "<noscript>Only this here</noscript>",
        ] {
            let dom = parse(html);
            assert_eq!(dom.to_text_with(&opts), dom.to_text());
            for node in dom.nodes() {
                assert_eq!(node.to_text_with(&opts), node.to_text());
            }
        }
    }

    #[test]
    fn wrap_breaks_running_text_at_spaces() {
        let opts = TextOptions::new().wrap(10);
        assert_eq!(
            with("<p>aaa bbb ccc ddd eee</p><p>f</p>", &opts),
            "aaa bbb\nccc ddd\neee\n\nf"
        );
        // A word longer than the width gets a line of its own, unbroken.
        assert_eq!(
            with("<p>a https://example.com/a/long/path b</p>", &opts),
            "a\nhttps://example.com/a/long/path\nb"
        );
        // Exactly the width fits; inline elements and entities count as text.
        assert_eq!(with("<p>12345 <b>789</b>0 x</p>", &opts), "12345 7890\nx");
        assert_eq!(with("<p>é&eacute;éé éé&nbsp;é</p>", &opts), "éééé éé é");
        // `<br>` and blocks start a new line, from which wrapping counts.
        assert_eq!(
            with("<p>aaaaaaa<br>bb cc dd ee</p><div>ff gg hh</div>", &opts),
            "aaaaaaa\nbb cc dd\nee\n\nff gg hh"
        );
        // Off: 0, and `None`.
        let long = "<p>one two three four five six seven</p>";
        assert_eq!(
            with(long, &TextOptions::new().wrap(0)),
            parse(long).to_text()
        );
        assert_eq!(TextOptions::new().wrap(0).wrap, None);
    }

    #[test]
    fn wrap_leaves_verbatim_text_and_tables_alone() {
        let opts = TextOptions::new().wrap(8);
        assert_eq!(
            with("<pre>a b c d e f g h i j</pre><p>a b c d e f</p>", &opts),
            "a b c d e f g h i j\n\na b c d\ne f"
        );
        assert_eq!(
            with("<textarea>x y z x y z x y z</textarea>", &opts),
            "x y z x y z x y z"
        );
        // Tab-separated rows are records: not wrapped.
        assert_eq!(
            with(
                "<table><tr><td>a b c d e<td>f g h i j</table><p>k l m n o p</p>",
                &opts
            ),
            "a b c d e\tf g h i j\n\nk l m n\no p"
        );
        // Text after a `<pre>` that dropped trailing blank lines is measured
        // from the right place.
        assert_eq!(
            with("<pre>12345678\n\n\n</pre>ab cd ef gh", &opts),
            "12345678\n\nab cd ef\ngh"
        );
    }

    #[test]
    fn aligned_tables() {
        let opts = TextOptions::new().aligned_tables(true);
        // Columns line up; the last cell of a row is not padded, a missing
        // one is not filled in, and an empty one keeps its column.
        assert_eq!(
            with(
                "<p>Before</p><table><tr><th>Name<th>Qty<th>Note\
                 <tr><td>Apples<td>12<td>ripe<tr><td>Kiwi<tr><td><td>3<td>x</table><p>After</p>",
                &opts,
            ),
            "Before\n\nName    Qty  Note\nApples  12   ripe\nKiwi\n        3    x\n\nAfter"
        );
        // Spans repeat, so every cell stays under its column.
        assert_eq!(
            with(
                "<table><tr><td rowspan=2>EU<td>10<td>12<tr><td colspan=2>n/a</table>",
                &opts,
            ),
            "EU  10   12\nEU  n/a  n/a"
        );
        // A cell is one line; the caption comes first; hidden content stays
        // hidden.
        assert_eq!(
            with(
                "<table><caption>Q <b>1</b></caption><tr><td><p>a</p><p>b</p><td>c<br>d\
                 <td><span hidden>secret</span>e</table>",
                &opts,
            ),
            "Q 1\na b  c d  e"
        );
        // Long cells pad their column to at most 60 characters.
        let long = "x".repeat(100);
        let out = with(
            &format!("<table><tr><td>{long}<td>a<tr><td>b<td>c</table>"),
            &opts,
        );
        assert_eq!(out, format!("{long}  a\nb{}  c", " ".repeat(59)));
        // Empty tables are nothing.
        assert_eq!(
            with("<p>a</p><table><tr><td></table><p>b</p>", &opts),
            "a\n\nb"
        );
    }

    #[test]
    fn layout_tables_are_written_as_usual_with_their_tables_aligned() {
        let opts = TextOptions::new().aligned_tables(true);
        let html = "<table><tr><td>Menu<td><table><tr><td>a<td>bbb<tr><td>cc<td>d</table>\
                    </table>";
        assert_eq!(with(html, &opts), "Menu\ta   bbb\ncc  d");
        assert_eq!(parse(html).to_text(), "Menu\ta\tbbb\ncc\td");
    }

    #[test]
    fn form_fields() {
        let opts = TextOptions::new().form_fields(true);
        let field = |html: &str| with(html, &opts);
        assert_eq!(field("<input>"), "[ ]");
        assert_eq!(field("<input value=' Ada  Lovelace '>"), "[ Ada Lovelace ]");
        assert_eq!(field("<input placeholder='Search…'>"), "[ Search… ]");
        assert_eq!(
            field("<input type=EMAIL value=a@b placeholder=p>"),
            "[ a@b ]"
        );
        assert_eq!(field("<input type=checkbox>"), "[ ]");
        assert_eq!(field("<input type=checkbox checked>"), "[x]");
        assert_eq!(field("<input type=radio>"), "( )");
        assert_eq!(field("<input type=Radio CHECKED>"), "(x)");
        assert_eq!(field("<input type=hidden value=csrf>"), "");
        assert_eq!(field("<input type=password value=hunter2>"), "[ ]");
        assert_eq!(
            field("<input type=password placeholder=Password>"),
            "[ Password ]"
        );
        assert_eq!(field("<input type=submit>"), "[ Submit ]");
        assert_eq!(field("<input type=submit value=Send>"), "[ Send ]");
        assert_eq!(field("<input type=reset>"), "[ Reset ]");
        assert_eq!(field("<input type=image alt=Go src=go.png>"), "[ Go ]");
        assert_eq!(field("<input hidden value=x>a"), "a");
        // A `<select>` shows its option in brackets; a `<textarea>` its text,
        // verbatim, as a block.
        assert_eq!(
            field("Size<select><option>S<option selected> M </select>then"),
            "Size [ M ] then"
        );
        assert_eq!(field("<select></select>"), "[ ]");
        assert_eq!(
            field("<p>Note: <textarea>\nline 1\n  line 2\n\n</textarea> sent</p>"),
            "Note:\n[ line 1\n  line 2 ]\nsent"
        );
        assert_eq!(field("<textarea></textarea>"), "[ ]");
        // Fields are set off from labels that run into them.
        assert_eq!(
            field("<label>Name</label><input value=x><label>Age</label><input value=3>"),
            "Name [ x ] Age [ 3 ]"
        );
        // Off by default: as `to_text`.
        assert_eq!(parse("<p>a <input value=x> b</p>").to_text(), "a b");
    }

    #[test]
    fn form_fields_wrap() {
        let opts = TextOptions::new().form_fields(true).wrap(12);
        assert_eq!(
            with("<p>Your name <input value='Ada L'> please</p>", &opts),
            "Your name\n[ Ada L ]\nplease"
        );
    }

    #[test]
    fn noscript_toggle() {
        let notice = "<p>The article text, much longer than the notice.</p>\
                      <noscript>Enable JavaScript.</noscript>";
        let shell = "<div id=app></div><noscript><p>All of the content</p></noscript>";
        for (html, auto) in [
            (notice, "The article text, much longer than the notice."),
            (shell, "All of the content"),
        ] {
            assert_eq!(with(html, &TextOptions::new()), auto);
            assert_eq!(parse(html).to_text(), auto);
        }
        let show = TextOptions::new().noscript(true);
        let hide = TextOptions::new().noscript(false);
        assert_eq!(
            with(notice, &show),
            "The article text, much longer than the notice.\n\nEnable JavaScript."
        );
        assert_eq!(with(shell, &hide), "");
        assert_eq!(with(shell, &show), "All of the content");
        assert_eq!(
            with(notice, &hide),
            "The article text, much longer than the notice."
        );
        // On a node too.
        let dom = parse(notice);
        let body = dom.root().unwrap();
        assert_eq!(
            body.to_text_with(&show),
            "The article text, much longer than the notice."
        );
        assert_eq!(
            dom.find_by_tag("noscript")
                .next()
                .unwrap()
                .to_text_with(&hide),
            "Enable JavaScript."
        );
    }

    #[test]
    fn everything_at_once_on_pages() {
        let opts = TextOptions::new()
            .wrap(40)
            .aligned_tables(true)
            .form_fields(true)
            .noscript(true);
        for html in [
            include_str!("pages/blog.html"),
            include_str!("pages/docs.html"),
            include_str!("pages/messy.html"),
        ] {
            let text = parse(html).to_text_with(&opts);
            assert!(text.lines().all(|l| l == l.trim_end()), "{text}");
            assert!(!text.contains("\n\n\n"));
        }
    }

    #[test]
    fn big_tables_stay_linear() {
        // A wide row over many short rows, and one huge cell: padding stays
        // bounded per cell.
        let n = 5_000;
        let mut html = String::from("<table><tr>");
        html.push_str(&"<td>w</td>".repeat(n));
        html.push_str(&format!("<tr><td>{}", "y".repeat(100_000)));
        html.push_str(&"<tr><td>r<td>s".repeat(n));
        html.push_str("</table>");
        let out = parse(&html).to_text_with(&TextOptions::new().aligned_tables(true));
        assert!(out.len() < 200 * n, "{} bytes", out.len());
        assert_eq!(out.matches('s').count(), n);
    }

    #[test]
    fn deep_nested_tables_stay_linear() {
        let depth = 20_000;
        let html = "<table><tr><td>x".repeat(depth);
        let start = std::time::Instant::now();
        let opts = TextOptions::new().aligned_tables(true).wrap(30);
        let out = parse(&html).to_text_with(&opts);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!(out.matches('x').count(), depth);
    }
}
