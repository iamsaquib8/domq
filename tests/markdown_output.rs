//! Tests for HTML → Markdown (`to_markdown`).
//!
//! Page snapshots live in `tests/snapshots/`. Regenerate with
//! `INSTA_UPDATE=always cargo test --test markdown_output` and review the diff.
#![cfg(feature = "markdown")]

use domq::parse;

fn md(html: &str) -> String {
    parse(html).to_markdown()
}

// --- blocks ------------------------------------------------------------------

#[test]
fn headings() {
    assert_eq!(
        md("<h1>One</h1><h2>Two</h2><h6>Six</h6>"),
        "# One\n\n## Two\n\n###### Six"
    );
    // Headings are a single line: breaks and nested blocks become spaces.
    assert_eq!(
        md("<h2>Head<br>line <p>block</p></h2>"),
        "## Head line block"
    );
    assert_eq!(md("<h1> </h1><p>x</p>"), "x");
}

#[test]
fn paragraphs_and_blocks() {
    assert_eq!(md("<p>a</p><p>b</p>"), "a\n\nb");
    assert_eq!(
        md("<div>a</div><div>b</div>text<span>c</span>"),
        "a\n\nb\n\ntextc"
    );
    assert_eq!(
        md("<section><div><p>deep</p></div></section>after"),
        "deep\n\nafter"
    );
    assert_eq!(md("<p>a</p><hr><p>b</p>"), "a\n\n---\n\nb");
}

#[test]
fn hard_breaks_use_a_backslash() {
    assert_eq!(md("<p>one<br>two</p>"), "one\\\ntwo");
    assert_eq!(md("<p>one <br> two</p>"), "one\\\ntwo");
    // A break at the edge of a paragraph is dropped.
    assert_eq!(md("<p><br>one<br></p><p>two</p>"), "one\n\ntwo");
    assert_eq!(md("<ul><li>a<br>b</li></ul>"), "- a\\\n  b");
}

#[test]
fn whitespace_collapses() {
    assert_eq!(md("<p>  a \n\t b   <b> c </b>  d </p>"), "a b **c** d");
    assert_eq!(md("<p>a&nbsp;&nbsp;b</p>"), "a b");
    assert_eq!(md("\n\n<p>x</p>\n\n"), "x");
}

// --- inline ------------------------------------------------------------------

#[test]
fn emphasis() {
    assert_eq!(md("<b>b</b> <strong>s</strong>"), "**b** **s**");
    assert_eq!(md("<i>i</i> <em>e</em>"), "*i* *e*");
    assert_eq!(
        md("<del>d</del> <s>s</s> <strike>k</strike>"),
        "~~d~~ ~~s~~ ~~k~~"
    );
    assert_eq!(md("<b><i>both</i></b>"), "***both***");
    // Whitespace moves outside the markers; empty spans vanish.
    assert_eq!(
        md("a<b> bold </b>b <i></i>c <em> </em>d"),
        "a **bold** b c d"
    );
    // Nested duplicates collapse.
    assert_eq!(md("<b>a <b>b</b> c</b>"), "**a b c**");
    // Spanning blocks: closed and reopened around each block.
    assert_eq!(md("<b><p>one</p><p>two</p></b>"), "**one**\n\n**two**");
}

#[test]
fn inline_code() {
    assert_eq!(
        md("<p>Run <code>cargo test</code> now</p>"),
        "Run `cargo test` now"
    );
    assert_eq!(md("<code>a`b</code>"), "``a`b``");
    assert_eq!(md("<code>`tick`</code>"), "`` `tick` ``");
    assert_eq!(md("<code>  a \n  b  </code>"), "`a b`");
    assert_eq!(md("<code>*not* [md]</code>"), "`*not* [md]`");
    assert_eq!(md("<p>x<code> </code>y</p>"), "xy");
    assert_eq!(md("<kbd>Ctrl</kbd>+<kbd>C</kbd>"), "`Ctrl`+`C`");
    assert_eq!(md("<p><code>a</code> b</p>"), "`a` b");
}

#[test]
fn adjacent_identical_spans_merge() {
    // `**a****b**` / `*a**b*` would misparse (rule of 3).
    assert_eq!(md("<b>a</b><b>b</b>"), "**ab**");
    assert_eq!(md("<em>a</em><em>b</em>"), "*ab*");
    assert_eq!(md("<strong>a</strong><b>b</b>c"), "**ab**c");
    assert_eq!(md("<del>a</del><s>b</s>"), "~~ab~~");
    assert_eq!(md("<b><i>a</i></b><b><i>b</i></b>"), "***ab***");
    assert_eq!(md("<b><i>a</i></b><b>b</b>"), "***a*b**");
    assert_eq!(md("<p><b>a</b><br><b>b</b></p>"), "**a**\\\n**b**");
    // Whitespace already keeps them apart.
    assert_eq!(md("<b>a</b> <b>b</b>"), "**a** **b**");
    // Links never merge.
    assert_eq!(md("<a href=x>a</a><a href=x>b</a>"), "[a](x)[b](x)");
}

#[test]
fn adjacent_code_spans_merge() {
    // Two spans side by side would read as one span with literal backticks.
    assert_eq!(md("<code>a</code><code>b</code>"), "`ab`");
    assert_eq!(md("<code>a`</code><code>b</code>"), "``a`b``");
    assert_eq!(md("<b><code>a</code></b><b><code>b</code></b>"), "**`ab`**");
    assert_eq!(md("<code>a</code> <code>b</code>"), "`a` `b`");
    assert_eq!(md("<p><code>a</code><br><code>b</code></p>"), "`a`\\\n`b`");
    assert_eq!(md("<code>a</code><b><code>b</code></b>"), "`a`**`b`**");
}

#[test]
fn known_limitation_emphasis_flanking() {
    // CommonMark won't close `**` between punctuation and a letter, so this
    // renders without bold; the text itself is exact. Documented in the module.
    assert_eq!(md("<b>Note:</b>Text"), "**Note:**Text");
}

#[test]
fn links() {
    assert_eq!(md("<a href='/x'>text</a>"), "[text](/x)");
    assert_eq!(md("<a href='/x' title='Title'>t</a>"), "[t](/x \"Title\")");
    assert_eq!(
        md(r#"<a href="/x" title='say "hi"'>t</a>"#),
        r#"[t](/x "say \"hi\"")"#
    );
    // No href: just the text.
    assert_eq!(md("<a name='top'>anchor</a>"), "anchor");
    assert_eq!(md("<a href=''>empty</a>"), "empty");
    // No text: the URL is the text.
    assert_eq!(
        md("<a href='https://e.com'></a>"),
        "[https://e.com](https://e.com)"
    );
    assert_eq!(
        md("<p>Mail: <a href='mailto:a@b.c'></a>!</p>"),
        "Mail: [mailto:a@b.c](mailto:a@b.c)!"
    );
    assert_eq!(md("<p><a href='/x'> </a>y</p>"), "[/x](/x) y");
    // Destinations with spaces or parentheses are wrapped in <…>.
    assert_eq!(md("<a href='/a b'>x</a>"), "[x](</a b>)");
    assert_eq!(
        md("<a href='https://en.wikipedia.org/wiki/Rust_(language)'>w</a>"),
        "[w](<https://en.wikipedia.org/wiki/Rust_(language)>)"
    );
    assert_eq!(md("<a href='/a<b>'>x</a>"), "[x](</a\\<b\\>>)");
    // Inline markup inside the text, and text escaping.
    assert_eq!(
        md("<a href='/x'>a <b>b</b> [c]</a>"),
        "[a **b** \\[c\\]](/x)"
    );
    // A link wrapping blocks links its first block only.
    assert_eq!(
        md("<a href='/card'><h3>Title</h3><p>Body</p></a>"),
        "### [Title](/card)\n\nBody"
    );
}

#[test]
fn images() {
    assert_eq!(md("<img src='a.png' alt='An image'>"), "![An image](a.png)");
    assert_eq!(
        md("<img src='a.png' alt='A' title='T'>"),
        "![A](a.png \"T\")"
    );
    assert_eq!(md("<img src='a b.png'>"), "![](<a b.png>)");
    assert_eq!(
        md("<img src='a.png' alt='[x] *y*'>"),
        "![\\[x\\] \\*y\\*](a.png)"
    );
    // No src: the alt text stands in.
    assert_eq!(md("<p>see <img alt='diagram'></p>"), "see diagram");
    assert_eq!(
        md("<a href='/'><img src='logo.png' alt='Home'></a>"),
        "[![Home](logo.png)](/)"
    );
}

// --- code blocks -------------------------------------------------------------

#[test]
fn fenced_code_blocks() {
    assert_eq!(
        md("<pre><code class='language-rust'>fn main() {\n    go();\n}\n</code></pre>"),
        "```rust\nfn main() {\n    go();\n}\n```"
    );
    assert_eq!(
        md("<pre class='lang-py'>print(1)</pre>"),
        "```py\nprint(1)\n```"
    );
    assert_eq!(md("<pre>\nplain</pre>"), "```\nplain\n```");
    // The fence outgrows any backtick run inside.
    assert_eq!(md("<pre>a ``` b</pre>"), "````\na ``` b\n````");
    // Markdown is not escaped inside code; HTML entities are decoded.
    assert_eq!(md("<pre>*a* &lt;b&gt; [c]</pre>"), "```\n*a* <b> [c]\n```");
    // Markup inside: text kept, `<br>` and blocks become line breaks.
    assert_eq!(
        md("<pre><span>a</span><br><b>b</b><div>c</div></pre>"),
        "```\na\nb\nc\n```"
    );
    assert_eq!(md("<pre>  </pre><p>x</p>"), "x");
    assert_eq!(md("<p>x</p><pre>y</pre><p>z</p>"), "x\n\n```\ny\n```\n\nz");
}

// --- lists -------------------------------------------------------------------

#[test]
fn unordered_lists() {
    assert_eq!(md("<ul><li>a</li><li>b</li></ul>"), "- a\n- b");
    assert_eq!(md("<ul><li>a<li>b</ul>"), "- a\n- b");
    assert_eq!(md("<p>x</p><ul><li>a</li></ul><p>y</p>"), "x\n\n- a\n\ny");
    // Empty items are dropped.
    assert_eq!(md("<ul><li></li><li> </li><li>b</li></ul>"), "- b");
}

#[test]
fn ordered_lists() {
    assert_eq!(md("<ol><li>a</li><li>b</li></ol>"), "1. a\n2. b");
    assert_eq!(md("<ol start='9'><li>a</li><li>b</li></ol>"), "9. a\n10. b");
    assert_eq!(md("<ol start='0'><li>z</li></ol>"), "0. z");
    assert_eq!(md("<ol start='junk'><li>a</li></ol>"), "1. a");
    assert_eq!(md("<ol><li></li><li>a</li></ol>"), "1. a");
    // CommonMark has no negative numbers (`-3.` would be a bullet): clamp to 0.
    assert_eq!(md("<ol start='-3'><li>a</li></ol>"), "0. a");
    assert_eq!(
        md("<ol start='99999999999'><li>a</li></ol>"),
        "999999999. a"
    );
}

#[test]
fn a_nested_ordered_list_not_starting_at_1_follows_a_blank_line() {
    // An ordered list can only interrupt a paragraph when it starts at 1, so
    // anything else after the item's text would be swallowed into it.
    for (html, want) in [
        (
            "<ul><li>Item<ol start=5><li>five</li><li>six</li></ol></li></ul>",
            "- Item\n\n  5. five\n  6. six",
        ),
        (
            "<ul><li>Item<ol start=0><li>zero</li></ol></li></ul>",
            "- Item\n\n  0. zero",
        ),
        (
            "<ol><li>One<ol start=3><li>three</li></ol></li></ol>",
            "1. One\n\n   3. three",
        ),
        (
            "<ul><li>Item<ol reversed><li>a</li><li>b</li><li>c</li></ol></li></ul>",
            "- Item\n\n  3. a\n  2. b\n  1. c",
        ),
        (
            "<ol><li>One<ol reversed><li>a</li><li>b</li></ol></li></ol>",
            "1. One\n\n   2. a\n   1. b",
        ),
        // The first item's own number counts.
        (
            "<ul><li>Item<ol><li value=7>a</li></ol></li></ul>",
            "- Item\n\n  7. a",
        ),
        (
            "<ul><li>Item<ol start=7><li value=1>a</li></ol></li></ul>",
            "- Item\n  1. a",
        ),
        // Starting at 1 (the default), or a bullet list, stays tight.
        (
            "<ul><li>Item<ol><li>a</li></ol></li></ul>",
            "- Item\n  1. a",
        ),
        (
            "<ul><li>Item<ol start=1><li>a</li></ol></li></ul>",
            "- Item\n  1. a",
        ),
        (
            "<ol start=5><li>Item<ul><li>a</li></ul></li></ol>",
            "5. Item\n   - a",
        ),
        (
            "<ol reversed><li>Item<ol reversed><li>a</li></ol></li></ol>",
            "1. Item\n   1. a",
        ),
    ] {
        assert_eq!(md(html), want, "{html}");
    }
}

#[test]
fn list_item_values_and_reversed_lists() {
    // Numbers are what a browser shows (renderers only honour the first).
    assert_eq!(md("<ol><li>a<li value=7>b<li>c</ol>"), "1. a\n7. b\n8. c");
    assert_eq!(md("<ol><li value=4>a<li>b</ol>"), "4. a\n5. b");
    assert_eq!(md("<ol reversed><li>a<li>b<li>c</ol>"), "3. a\n2. b\n1. c");
    assert_eq!(md("<ol reversed start=10><li>a<li>b</ol>"), "10. a\n9. b");
    assert_eq!(md("<ol reversed start=1><li>a<li>b</ol>"), "1. a\n0. b");
    // `reversed` means nothing on a bullet list.
    assert_eq!(md("<ul reversed><li>a<li>b</ul>"), "- a\n- b");
}

#[test]
fn adjacent_lists_stay_separate() {
    // Same marker after a blank line would continue the first list.
    assert_eq!(md("<ul><li>a</li></ul><ul><li>b</li></ul>"), "- a\n\n* b");
    assert_eq!(
        md("<ul><li>a</li></ul><ul><li>b</li></ul><ul><li>c</li></ul>"),
        "- a\n\n* b\n\n- c"
    );
    assert_eq!(
        md("<ol><li>a</li></ol><ol start=5><li>b</li></ol>"),
        "1. a\n\n5) b"
    );
    assert_eq!(
        md("<ul><li>x<ul><li>a</li></ul><ul><li>b</li></ul></li></ul>"),
        "- x\n  - a\n\n  * b"
    );
    // Wrappers that leave no trace in Markdown don't separate them either.
    assert_eq!(
        md("<div><ul><li>a</li></ul></div><!-- c --><div><ul><li>b</li></ul></div>"),
        "- a\n\n* b"
    );
    assert_eq!(
        md("<ul><li>a<ul><li>x</li></ul></li></ul><ul><li>b</li></ul>"),
        "- a\n  - x\n\n* b"
    );
    // Anything in between, or a different kind, already separates them.
    assert_eq!(
        md("<ul><li>a</li></ul><p>p</p><ul><li>b</li></ul>"),
        "- a\n\np\n\n- b"
    );
    assert_eq!(md("<ul><li>a</li></ul><ol><li>b</li></ol>"), "- a\n\n1. b");
    assert_eq!(md("<ul><li>*</li></ul><ul><li>b</li></ul>"), "- \\*\n\n* b");
    // Lists in different items are apart already: no switch needed.
    assert_eq!(
        md("<ul><li><ul><li>a</li></ul></li><li><ul><li>b</li></ul></li></ul>"),
        "- - a\n- - b"
    );
}

#[test]
fn nested_lists() {
    assert_eq!(
        md("<ul><li>a<ul><li>b</li><li>c<ol><li>d</li></ol></li></ul></li><li>e</li></ul>"),
        "- a\n  - b\n  - c\n    1. d\n- e"
    );
    // Continuation indent follows the marker width.
    assert_eq!(
        md("<ol start='10'><li>ten<ul><li>x</li></ul></li></ol>"),
        "10. ten\n    - x"
    );
    // A list as an item's first content shares its line.
    assert_eq!(md("<ul><li><ul><li>x</li></ul></li></ul>"), "- - x");
    // Text after a nested list needs a blank line, or it would join the list.
    assert_eq!(
        md("<ul><li>a<ul><li>b</li></ul>tail</li><li>c</li></ul>"),
        "- a\n  - b\n\n  tail\n- c"
    );
}

#[test]
fn list_items_with_blocks() {
    assert_eq!(
        md("<ul><li><p>one</p><p>two</p></li><li>next</li></ul>"),
        "- one\n\n  two\n- next"
    );
    assert_eq!(
        md("<ol><li>run:<pre>cargo test</pre></li></ol>"),
        "1. run:\n\n   ```\n   cargo test\n   ```"
    );
    assert_eq!(
        md("<ul><li>quote<blockquote><p>q1</p><p>q2</p></blockquote></li></ul>"),
        "- quote\n\n  > q1\n  >\n  > q2"
    );
    assert_eq!(
        md("<ul><li><h3>Title</h3>text</li></ul>"),
        "- ### Title\n\n  text"
    );
}

#[test]
fn li_outside_a_list() {
    assert_eq!(md("<li>orphan</li>"), "- orphan");
    assert_eq!(md("<div><li>a</li></div>"), "- a");
}

// --- quotes ------------------------------------------------------------------

#[test]
fn blockquotes() {
    assert_eq!(md("<blockquote>quoted</blockquote>"), "> quoted");
    assert_eq!(
        md("<blockquote><p>a</p><p>b</p></blockquote>"),
        "> a\n>\n> b"
    );
    assert_eq!(
        md("<blockquote><p>a</p><blockquote><p>b</p></blockquote></blockquote>"),
        "> a\n>\n> > b"
    );
    assert_eq!(
        md("<blockquote><ul><li>x</li><li>y</li></ul></blockquote>"),
        "> - x\n> - y"
    );
    assert_eq!(
        md("<p>before</p><blockquote>q</blockquote><p>after</p>"),
        "before\n\n> q\n\nafter"
    );
    assert_eq!(md("<blockquote>a<br>b</blockquote>"), "> a\\\n> b");
}

// --- tables ------------------------------------------------------------------

#[test]
fn tables() {
    assert_eq!(
        md("<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>"),
        "| A | B |\n| --- | --- |\n| 1 | 2 |"
    );
    // No header cells: the first row becomes the header.
    assert_eq!(
        md("<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>"),
        "| a | b |\n| --- | --- |\n| c | d |"
    );
    // Rows are never reordered: a later `<thead>`/`<th>` row stays where it is
    // and the first row is the header.
    assert_eq!(
        md("<table><tbody><tr><td>1</td></tr></tbody><thead><tr><td>H</td></tr></thead></table>"),
        "| 1 |\n| --- |\n| H |"
    );
    assert_eq!(
        md("<table><tr><td>a</td></tr><tr><th>H</th></tr></table>"),
        "| a |\n| --- |\n| H |"
    );
    assert_eq!(
        md(
            "<table><thead><tr><th>H</th></tr></thead><tr><td>a</td></tr><tr><th>H2</th></tr></table>"
        ),
        "| H |\n| --- |\n| a |\n| H2 |"
    );
}

#[test]
fn table_cells_are_inline() {
    assert_eq!(
        md(
            "<table><tr><td>a<br>b</td><td><p>p1</p><p>p2</p></td><td><ul><li>x</li><li>y</li></ul></td></tr></table>"
        ),
        "| a b | p1 p2 | x y |\n| --- | --- | --- |"
    );
    assert_eq!(
        md("<table><tr><td>a|b</td><td><code>c|d</code></td><td><b>e</b></td></tr></table>"),
        "| a\\|b | `c\\|d` | **e** |\n| --- | --- | --- |"
    );
    // A nested table is flattened into its cell.
    assert_eq!(
        md(
            "<table><tr><td><table><tr><td>in1</td><td>in2</td></tr></table></td><td>o</td></tr></table>"
        ),
        "| in1 in2 | o |\n| --- | --- |"
    );
}

#[test]
fn ragged_tables_are_padded() {
    assert_eq!(
        md(
            "<table><tr><th>A</th></tr><tr><td>1</td><td>2</td><td>3</td></tr><tr><td></td><td>x</td></tr></table>"
        ),
        "| A | | |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| | x | |"
    );
}

#[test]
fn table_extras() {
    // Captions and stray text inside the table come before it — where a
    // browser draws them, even when the source puts them after the rows.
    assert_eq!(
        md("<table><caption>Cap</caption><tr><td>a</td></tr></table>"),
        "Cap\n\n| a |\n| --- |"
    );
    assert_eq!(
        md("<table><tr><td>a</td></tr><caption>Cap</caption></table>"),
        "Cap\n\n| a |\n| --- |"
    );
    assert_eq!(md("<table></table><p>x</p>"), "x");
    assert_eq!(
        md("<ul><li>item<table><tr><td>v</td></tr></table></li></ul>"),
        "- item\n\n  | v |\n  | --- |"
    );
    // Implicitly closed rows and cells.
    assert_eq!(
        md("<table><tr><th>A<th>B<tr><td>1<td>2</table>"),
        "| A | B |\n| --- | --- |\n| 1 | 2 |"
    );
}

#[test]
fn definition_lists() {
    assert_eq!(
        md("<dl><dt>Term</dt><dd>Definition</dd><dt>T2</dt><dd>D2</dd></dl>"),
        "**Term**\n\nDefinition\n\n**T2**\n\nD2"
    );
}

// --- skipping and escaping ---------------------------------------------------

#[test]
fn elements_hidden_by_attribute_or_inline_style_are_skipped() {
    assert_eq!(
        md("<p>Shown <a href=x hidden>secret</a><b style='display: none'>gone</b>text</p>"),
        "Shown text"
    );
    assert_eq!(
        md("<ul><li>a<li style='visibility:hidden'>b<li>c</ul>"),
        "- a\n- c"
    );
}

#[test]
fn select_is_the_option_it_shows() {
    // #107: not a paragraph per option.
    assert_eq!(
        md(
            "<select><option>Afghanistan</option><option>Albania</option><option>Algeria</option></select>"
        ),
        "Afghanistan"
    );
    assert_eq!(
        md("<p><b>Size</b><select><option>S<option selected>*M*</select></p><h2>Next</h2>"),
        "**Size** \\*M\\*\n\n## Next"
    );
    assert_eq!(
        md("<h3>Pick <select><option>one<option>two</select></h3>"),
        "### Pick one"
    );
    assert_eq!(
        md("<table><tr><th>Qty<tr><td><select><option>1<option>2</select></table>"),
        "| Qty |\n| --- |\n| 1 |"
    );
    assert_eq!(md("<p>a<select hidden><option>x</select>b</p>"), "ab");
    assert_eq!(md("<ul><li><select><option>x</select></ul>"), "- x");
}

#[test]
fn hidden_elements_are_skipped() {
    assert_eq!(
        md("<head><title>T</title></head><p>a<script>x</script><style>s</style>b</p>"),
        "ab"
    );
    // `<title>` is metadata even without a `<head>` around it.
    assert_eq!(md("<!doctype html><title>T</title><p>x</p>"), "x");
    assert_eq!(
        md("<p>a<datalist><option>o</option></datalist><noembed>n</noembed>b</p>"),
        "ab"
    );
    assert_eq!(
        md("<template><p>t</p></template><noscript>n</noscript><svg><text>s</text></svg><p>x</p>"),
        "x"
    );
    assert_eq!(md("<!doctype html><!-- c --><p>x<!-- y -->z</p>"), "xz");
}

#[test]
fn escapes_inline_syntax() {
    assert_eq!(
        md(r"<p>a\b *c* `d` [e] ~f~</p>"),
        r"a\\b \*c\* \`d\` \[e\] \~f\~"
    );
    assert_eq!(
        md("<p>_em_ and snake_case_name</p>"),
        r"\_em\_ and snake_case_name"
    );
    assert_eq!(md("<p>&lt;div&gt; and 1 &lt; 2</p>"), r"\<div> and 1 < 2");
    assert_eq!(
        md("<p>&amp;copy; vs AT&amp;T &amp; co</p>"),
        r"\&copy; vs AT\&T & co"
    );
}

#[test]
fn escapes_line_start_syntax() {
    assert_eq!(md("<p># not a heading</p>"), r"\# not a heading");
    assert_eq!(md("<p>&gt; not a quote</p>"), r"\> not a quote");
    assert_eq!(md("<p>- not a list</p>"), r"\- not a list");
    assert_eq!(md("<p>+ not a list</p>"), r"\+ not a list");
    assert_eq!(md("<p>1. not a list</p>"), r"1\. not a list");
    assert_eq!(md("<p>2) not a list</p>"), r"2\) not a list");
    assert_eq!(md("<p>---</p>"), r"\---");
    assert_eq!(md("<p>===</p>"), r"\===");
    // After a hard break is a line start too.
    assert_eq!(md("<p>a<br>- b</p>"), "a\\\n\\- b");
    // Item text starts a line.
    assert_eq!(md("<ul><li># x</li></ul>"), r"- \# x");
}

#[test]
fn escapes_block_syntax_formed_across_nodes() {
    // `<span>1</span>. x` and React's `1<!-- -->. x` read as an ordered list
    // once the nodes are joined (checked with markdown-it and cmark-gfm).
    assert_eq!(
        md("<p><span>1</span>. Introduction</p>"),
        r"1\. Introduction"
    );
    assert_eq!(md("<p>1<!-- -->. Introduction</p>"), r"1\. Introduction");
    assert_eq!(md("<p>2024<!-- -->) was a year</p>"), r"2024\) was a year");
    assert_eq!(
        md("<p><b>1</b>. Not at the start</p>"),
        "**1**. Not at the start"
    );
    // After a hard break, and as the first thing in an item or a quote.
    assert_eq!(md("<p>a<br><i></i>3<!-- -->. b</p>"), "a\\\n3\\. b");
    assert_eq!(md("<ul><li>1<!-- -->. x</li></ul>"), r"- 1\. x");
    assert_eq!(md("<blockquote>1<!-- -->. x</blockquote>"), r"> 1\. x");
    // Not a marker: a decimal, a longer run, no space, a heading's text.
    assert_eq!(md("<p>1<!-- -->.5 apples</p>"), "1.5 apples");
    assert_eq!(md("<p>1234567890<!-- -->. x</p>"), "1234567890. x");
    assert_eq!(md("<h2><span>1</span>. Intro</h2>"), "## 1. Intro");
    assert_eq!(md("<p>x<!-- -->1. y</p>"), "x1. y");
    // A delimiter-row lookalike after a hard break would turn the line above
    // into a table header.
    assert_eq!(md("<p>a|b<br>|---|---|</p>"), "a|b\\\n\\|---\\|---\\|");
    assert_eq!(md("<p>a|b<br>:-:|--</p>"), "a|b\\\n:-:\\|--");
    assert_eq!(md("<p>|---|---|</p>"), "|---|---|");
    assert_eq!(md("<p>a|b<br>x|---|</p>"), "a|b\\\nx|---|");
}

#[test]
fn a_rule_first_in_a_bullet_item_stays_in_its_item() {
    // `- ---` is one thematic break, and the list would be gone.
    assert_eq!(md("<ul><li><hr></li></ul>"), "- ***");
    assert_eq!(md("<ul><li><ul><li><hr></li></ul></li></ul>"), "- - ***");
    assert_eq!(md("<ol><li><hr>x</li></ol>"), "1. ---\n\n   x");
    assert_eq!(md("<ul><li>a<hr>b</li></ul>"), "- a\n\n  ---\n\n  b");
    assert_eq!(md("<blockquote><hr></blockquote>"), "> ---");
}

#[test]
fn does_not_over_escape_prose() {
    let prose = "Hello, world. It costs $3.50 - or 3.5 - and a-b is fine (really!) #hashtag C# 100% #1: ok?";
    assert_eq!(md(&format!("<p>{prose}</p>")), prose);
    assert_eq!(md("<p>Version 1.2.3 is out.</p>"), "Version 1.2.3 is out.");
    assert_eq!(md("<p>-5 degrees, +3 points</p>"), "-5 degrees, +3 points");
    assert_eq!(md("<p>x</p><p>2024. A year.</p>"), "x\n\n2024\\. A year.");
}

#[test]
fn trailing_heading_hashes_are_escaped() {
    assert_eq!(md("<h2>C #</h2>"), r"## C \#");
}

#[test]
fn output_has_no_stray_whitespace() {
    let out = md(
        "<div> <p> a </p> </div> <ul> <li> b </li> </ul> <blockquote> <p> c </p> <p> d </p> </blockquote>",
    );
    assert_eq!(out, "a\n\n- b\n\n> c\n>\n> d");
    assert!(out.lines().all(|l| l == l.trim_end()), "{out:?}");
    assert_eq!(md(""), "");
    assert_eq!(md("<script>x</script>"), "");
}

#[test]
fn node_to_markdown() {
    let dom = parse("<div><h2>T</h2><p>a <b>b</b></p></div><p>other</p>");
    let div = dom.find_by_tag("div").next().unwrap();
    assert_eq!(div.to_markdown(), "## T\n\na **b**");
    let b = dom.find_by_tag("b").next().unwrap();
    assert_eq!(b.to_markdown(), "**b**");
    let li = parse("<ol><li>x</li></ol>");
    assert_eq!(li.find_by_tag("li").next().unwrap().to_markdown(), "- x");
}

#[test]
fn node_to_markdown_on_a_hidden_element_shows_it() {
    let dom = parse(
        "<head><title>Tom &amp; *Jerry*</title><script>run()</script></head>\
         <body><template><h2>T</h2><p>a <b>b</b></p></template>\
         <noscript>Enable <b>JS</b></noscript><p>Visible text<script>s()</script></p></body>",
    );
    let first = |tag: &'static str| dom.find_by_tag(tag).next().unwrap();
    // Hidden only applies inside the node, never to the node itself.
    assert_eq!(first("title").to_markdown(), r"Tom & \*Jerry\*");
    assert_eq!(first("template").to_markdown(), "## T\n\na **b**");
    assert_eq!(first("noscript").to_markdown(), "Enable **JS**");
    assert_eq!(first("script").to_markdown(), "run()");
    // Hidden descendants stay hidden, and the whole document is unchanged.
    assert_eq!(first("head").to_markdown(), "");
    assert_eq!(first("body").to_markdown(), "Visible text");
    assert_eq!(dom.to_markdown(), "Visible text");
    assert_eq!(md("<title>T</title><p>x</p>"), "x");
}

#[test]
fn noscript_is_shown_when_it_holds_the_content() {
    // A page that renders with script and ships its content in <noscript>
    // (as Discourse forums do): shown, as with scripting off.
    let shell = "<body><div id=app></div><noscript><h1>Thread</h1>\
                 <p>The first post, with <b>enough</b> words.</p></noscript></body>";
    assert_eq!(
        md(shell),
        "# Thread\n\nThe first post, with **enough** words."
    );
    // A notice next to real content stays hidden.
    let page = "<body><noscript>Please enable JavaScript.</noscript>\
                <article><p>The real article text, longer than the notice.</p></article></body>";
    assert_eq!(md(page), "The real article text, longer than the notice.");
}

macro_rules! page_snapshot {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let html = include_str!(concat!("pages/", $file));
            insta::assert_snapshot!(parse(html).to_markdown());
        }
    };
}

page_snapshot!(page_blog, "blog.html");
page_snapshot!(page_docs, "docs.html");
page_snapshot!(page_messy, "messy.html");

// --- MarkdownOptions tests ----------------------------------------------------

use domq::{ImageStyle, LinkStyle, MarkdownOptions};

#[test]
fn markdown_options_link_style_reference() {
    let html = "<p>Visit <a href='https://example.com' title='Home'>Example</a> and \
                <a href='https://example.com' title='Home'>again</a>, then \
                <a href='/about'>About</a>.</p>";
    let dom = parse(html);
    let opts = MarkdownOptions::default().link_style(LinkStyle::Reference);
    assert_eq!(
        dom.to_markdown_with(&opts),
        "Visit [Example][1] and [again][1], then [About][2].\n\n\
         [1]: https://example.com \"Home\"\n\
         [2]: /about"
    );
}

#[test]
fn markdown_options_link_style_footer() {
    let html = "<p>Visit <a href='https://example.com' title='Home'>Example</a> and \
                <a href='https://example.com' title='Home'>again</a>, then \
                <a href='https://rust-lang.org'>Rust</a>.</p>";
    let dom = parse(html);
    let opts = MarkdownOptions::default().link_style(LinkStyle::Footer);
    assert_eq!(
        dom.to_markdown_with(&opts),
        "Visit Example [1] and again [1], then Rust [2].\n\n\
         ### Links\n\n\
         1. [Example](https://example.com \"Home\")\n\
         2. [Rust](https://rust-lang.org)"
    );
}

#[test]
fn markdown_options_image_styles() {
    let html = "<p>Photo: <img src='photo.jpg' alt='A cat' title='Cute cat'> end</p>";
    let dom = parse(html);

    // Keep (default)
    let opts_keep = MarkdownOptions::default().image_style(ImageStyle::Keep);
    assert_eq!(
        dom.to_markdown_with(&opts_keep),
        "Photo: ![A cat](photo.jpg \"Cute cat\") end"
    );

    // AltOnly
    let opts_alt = MarkdownOptions::default().image_style(ImageStyle::AltOnly);
    assert_eq!(dom.to_markdown_with(&opts_alt), "Photo: A cat end");

    // Drop
    let opts_drop = MarkdownOptions::default().image_style(ImageStyle::Drop);
    assert_eq!(dom.to_markdown_with(&opts_drop), "Photo: end");
}

#[test]
fn markdown_options_drop_data_uris() {
    let html = "<p>An <img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==' alt='Red dot'> \
                and a <a href='data:text/plain;charset=utf-8,hello'>data link</a>.</p>";
    let dom = parse(html);

    // Default retains data: URIs
    let md_default = dom.to_markdown();
    assert!(md_default.contains("![Red dot](data:image/png;base64,"));
    assert!(md_default.contains("[data link](data:text/plain;charset=utf-8,hello)"));

    // drop_data_uris = true strips them
    let opts = MarkdownOptions::default().drop_data_uris(true);
    assert_eq!(dom.to_markdown_with(&opts), "An Red dot and a data link.");
}

#[test]
fn drop_data_uris_does_not_panic_on_multibyte_urls() {
    // Byte index 5 falls inside 'é' for "ééé"; slicing by chars would panic (#88).
    let html = "<p><a href=\"ééé\">x</a> <img src=\"ééé\" alt=\"y\"></p>";
    let dom = parse(html);
    let opts = MarkdownOptions::default().drop_data_uris(true);
    let md = dom.to_markdown_with(&opts);
    assert!(md.contains("[x]("), "{md}");
    assert!(md.contains("![y]("), "{md}");
    assert!(!md.contains("data:"), "{md}");

    // Every MarkdownOptions combination must stay panic-free on these hrefs.
    for drop in [false, true] {
        for link in [LinkStyle::Inline, LinkStyle::Reference, LinkStyle::Footer] {
            for image in [ImageStyle::Keep, ImageStyle::AltOnly, ImageStyle::Drop] {
                let o = MarkdownOptions::default()
                    .drop_data_uris(drop)
                    .link_style(link)
                    .image_style(image);
                let _ = dom.to_markdown_with(&o);
            }
        }
    }
}

#[test]
fn markdown_options_base_url() {
    let html =
        "<p>Read <a href='post.html'>post</a> and see <img src='../img/logo.png' alt='Logo'>.</p>";
    let dom = parse(html);

    let opts = MarkdownOptions::default().base_url("https://example.com/blog/2026/");
    assert_eq!(
        dom.to_markdown_with(&opts),
        "Read [post](https://example.com/blog/2026/post.html) and see ![Logo](https://example.com/blog/img/logo.png)."
    );

    // Combined with LinkStyle::Reference
    let opts_ref = MarkdownOptions::default()
        .base_url("https://example.com/blog/2026/")
        .link_style(LinkStyle::Reference);
    assert_eq!(
        dom.to_markdown_with(&opts_ref),
        "Read [post][1] and see ![Logo](https://example.com/blog/img/logo.png).\n\n\
         [1]: https://example.com/blog/2026/post.html"
    );
}

#[test]
fn markdown_options_chunks() {
    let html = "<h1>Title</h1><p>Visit <a href='/page'>Page</a>.</p>";
    let dom = parse(html);

    let opts = MarkdownOptions::default()
        .base_url("https://example.com/")
        .link_style(LinkStyle::Reference);
    // The base URL applies; the reference style does not (a chunk stands
    // alone, so its links are inline).
    let chunks = dom.to_markdown_chunks_with(1000, &opts);
    assert_eq!(chunks.len(), 1);
    assert_eq!(
        chunks[0].markdown,
        "# Title\n\nVisit [Page](https://example.com/page)."
    );
}

// The footer link style (#97): `text [1]` with a list, no dangling references.

#[test]
fn footer_links_are_citations_and_entries_keep_their_markup() {
    use domq::{LinkStyle, MarkdownOptions};
    let opts = MarkdownOptions::default().link_style(LinkStyle::Footer);
    let md = |html: &str| parse(html).to_markdown_with(&opts);
    // The repro: an image-only link and a link with emphasis and underscores.
    assert_eq!(
        md("<p><a href=\"/x\"><img src=\"i.png\" alt=\"Logo\"></a> \
            <a href=\"/y\"><b>bold *x*</b> text_with_under</a></p>"),
        "![Logo](i.png) [1] **bold \\*x\\*** text_with_under [2]\n\n\
         ### Links\n\n\
         1. [![Logo](i.png)](/x)\n\
         2. [**bold \\*x\\*** text_with_under](/y)"
    );
    // Link text is escaped in the list, like the text itself.
    assert_eq!(
        md("<p>See <a href=/a>A *star*</a>, <a href=/b title=T>[B]</a>.</p>"),
        "See A \\*star\\* [1], \\[B\\] [2].\n\n\
         ### Links\n\n\
         1. [A \\*star\\*](/a)\n\
         2. [\\[B\\]](/b \"T\")"
    );
    // Hidden content is not link text; a hard break is a space; an empty
    // link reads as its URL, inline and in the list.
    assert_eq!(
        md(
            "<p><a href=/x><span hidden>hid</span>shown</a> <a href=/z>a<br>b</a> <a href=/q></a></p>"
        ),
        "shown [1] a\\\nb [2] /q [3]\n\n\
         ### Links\n\n\
         1. [shown](/x)\n\
         2. [a b](/z)\n\
         3. [/q](/q)"
    );
    // The same link twice shares its number.
    assert_eq!(
        md("<p><a href=/x>A</a> and <a href=/x>again</a></p>"),
        "A [1] and again [1]\n\n### Links\n\n1. [A](/x)"
    );
    // Without links there is no footer.
    assert_eq!(md("<p>plain</p>"), "plain");
}

// Tables with colspan and rowspan (#98).

/// The cells of a Markdown table's rows (the delimiter row skipped), split at
/// unescaped pipes.
fn md_table(md: &str) -> Vec<Vec<String>> {
    md.lines()
        .filter(|l| l.starts_with('|') && !l.starts_with("| ---"))
        .map(|l| {
            let inner = l.trim_start_matches('|').trim_end_matches('|');
            inner.split(" |").map(|c| c.trim().to_string()).collect()
        })
        .collect()
}

#[test]
fn spanned_cells_keep_their_columns() {
    // The repro: `Rank` sat over column 3 and its value under column 4.
    assert_eq!(
        md(
            "<table><tr><th>Name</th><th colspan=\"2\">Score</th><th>Rank</th></tr>\
            <tr><td>A</td><td>1</td><td>2</td><td>3</td></tr></table>"
        ),
        "| Name | Score | | Rank |\n| --- | --- | --- | --- |\n| A | 1 | 2 | 3 |"
    );
    // A rowspan leaves empty cells below its anchor; row groups end it.
    assert_eq!(
        md(
            "<table><thead><tr><th>Region</th><th>Q1</th><th>Q2</th></tr></thead>\
            <tbody><tr><td rowspan=2>EU</td><td>10</td><td>12</td></tr>\
            <tr><td colspan=2>n/a</td></tr></tbody></table>"
        ),
        "| Region | Q1 | Q2 |\n| --- | --- | --- |\n| EU | 10 | 12 |\n| | n/a | |"
    );
    assert_eq!(
        md(
            "<table><thead><tr><th rowspan=3>H</th><th>a</th></tr></thead>\
            <tbody><tr><td>1</td><td>2</td></tr></tbody></table>"
        ),
        "| H | a |\n| --- | --- |\n| 1 | 2 |"
    );
    // `rowspan=0` covers the rest of its group.
    assert_eq!(
        md(
            "<table><tr><td rowspan=0>a</td><td>b</td></tr><tr><td>c</td></tr><tr><td>d</td></tr></table>"
        ),
        "| a | b |\n| --- | --- |\n| | c |\n| | d |"
    );
    // Both at once, and a rowspan reaching past a short row.
    assert_eq!(
        md(
            "<table><tr><td>x</td><td rowspan=2 colspan=2>big</td></tr><tr><td>y</td></tr>\
            <tr><td>1</td><td>2</td><td>3</td></tr></table>"
        ),
        "| x | big | |\n| --- | --- | --- |\n| y | | |\n| 1 | 2 | 3 |"
    );
    // Invalid or missing spans are 1; formatting stays in the cell.
    assert_eq!(
        md("<table><tr><td colspan=x rowspan=-2><b>a</b></td><td colspan=' 2'>b</td></tr></table>"),
        "| **a** | b | |\n| --- | --- | --- |"
    );
}

#[test]
fn the_markdown_grid_matches_table_rows() {
    for html in [
        "<table><tr><th>Name</th><th colspan=2>Score</th><th>Rank</th></tr><tr><td>A</td><td>1</td><td>2</td><td>3</td></tr></table>",
        "<table><thead><tr><th>R</th><th>Q1</th><th>Q2</th></tr></thead><tbody><tr><td rowspan=2>EU</td><td>10</td><td>12</td></tr><tr><td colspan=2>n/a</td></tr></tbody></table>",
        "<table><tr><td rowspan=0>a</td><td>b</td></tr><tr><td>c</td></tr><tr><td>d</td></tr></table>",
        "<table><tr><td>x</td><td rowspan=2 colspan=2>big</td></tr><tr><td>y</td></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>",
        "<table><tr><td rowspan=4>a</td></tr><tr><td>b</td></tr></table>",
        "<table><tr><td colspan=3>wide</td></tr><tr><td>1</td><td rowspan=2>2</td><td>3</td></tr><tr><td>4</td><td>5</td></tr></table>",
        "<table><tbody><tr><td rowspan=5>a</td><td>b</td></tr></tbody><tbody><tr><td>c</td></tr><tr><td>d</td><td>e</td></tr></tbody></table>",
    ] {
        let dom = parse(html);
        let table = dom.find_by_tag("table").next().unwrap();
        let rows = table.table_rows();
        let grid = md_table(&dom.to_markdown());
        assert_eq!(grid.len(), rows.len(), "{html}");
        let width = rows.iter().map(Vec::len).max().unwrap();
        for (g, r) in grid.iter().zip(&rows) {
            // The same number of columns in every row, and each cell either
            // the text of its slot or empty (a slot a span covers).
            assert_eq!(g.len(), width, "{html}: {grid:?}");
            for (i, cell) in g.iter().enumerate() {
                if let Some(want) = r.get(i) {
                    assert!(
                        cell.is_empty() || cell == want,
                        "{html}: {grid:?} vs {rows:?}"
                    );
                }
            }
        }
        // Every slot's text appears at its anchor: the first slot of each
        // distinct run of equal cells in table_rows.
        let texts = |rows: &[Vec<String>]| {
            let mut all: Vec<String> = rows
                .iter()
                .flatten()
                .filter(|c| !c.is_empty())
                .cloned()
                .collect();
            all.dedup();
            all
        };
        let anchors: Vec<String> = grid
            .iter()
            .flatten()
            .filter(|c| !c.is_empty())
            .cloned()
            .collect();
        for t in texts(&rows) {
            assert!(anchors.contains(&t), "{html}: {t} missing from {grid:?}");
        }
    }
}

#[test]
fn hostile_spans_are_bounded() {
    // Every cell asks for 1000 x 1000; the budget turns most into 1 x 1.
    let cell = "<td colspan=1000 rowspan=1000>x</td>";
    let html = format!(
        "<table>{}</table>",
        format!("<tr>{}</tr>", cell.repeat(50)).repeat(50)
    );
    let start = std::time::Instant::now();
    let out = md(&html);
    assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
    // Bounded by a fixed allowance plus a multiple of the table's own cells.
    assert!(out.len() < 8_000_000, "{} bytes", out.len());
    let html = format!(
        "<table><tr>{}</tr></table>",
        "<td colspan=1000>x</td>".repeat(5000)
    );
    let out = md(&html);
    assert!(out.len() < 8_000_000, "{} bytes", out.len());
}

// Character references in link destinations and titles (#105).

/// What a CommonMark parser makes of a link destination: its backslash
/// escapes and the few character references these tests use, decoded.
fn commonmark_destination(dest: &str) -> String {
    let dest = dest
        .strip_prefix('<')
        .and_then(|d| d.strip_suffix('>'))
        .unwrap_or(dest);
    let mut out = String::new();
    let mut rest = dest;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' if rest.starts_with(|n: char| n.is_ascii_punctuation()) => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
            '&' => {
                let end = rest.find(';').filter(|&e| e <= 32);
                let decoded = end.and_then(|e| match &rest[..e] {
                    "amp" => Some(('&', e)),
                    "lt" => Some(('<', e)),
                    "gt" => Some(('>', e)),
                    "quot" => Some(('"', e)),
                    n => n
                        .strip_prefix('#')
                        .and_then(|n| match n.strip_prefix(['x', 'X']) {
                            Some(h) => u32::from_str_radix(h, 16).ok(),
                            None => n.parse().ok(),
                        })
                        .and_then(char::from_u32)
                        .map(|ch| (ch, e)),
                });
                match decoded {
                    Some((ch, e)) => {
                        out.push(ch);
                        rest = &rest[e + 1..];
                    }
                    None => out.push('&'),
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[test]
fn character_references_in_destinations_keep_the_url() {
    for href in [
        "/x?a=1&amp;b=2",
        "/search?q=&lt;b&gt;",
        "/x?a=1&b=2&c=3",
        "/x?a=1&#38;b",
        "/x&#x26;y;",
        "/x?q=a&amp;amp;amp;b",
        "/a&b;c",
        "/a&copy=1&notin=2",
        "/p&amp;",
        "/&",
        "/x y&amp;z",
        "/x(1)&lt;",
    ] {
        // The attribute is decoded once by the HTML parser, then written.
        let html = format!("<a href=\"{}\">t</a>", href.replace('&', "&amp;"));
        let dom = parse(&html);
        let want = dom.root().unwrap().attr("href").unwrap().to_string();
        let out = dom.to_markdown();
        let dest = out
            .strip_prefix("[t](")
            .and_then(|r| r.strip_suffix(')'))
            .unwrap_or_else(|| panic!("{out}"));
        assert_eq!(commonmark_destination(dest), want, "{href}: {out}");
    }
    assert_eq!(
        md("<a href=\"/x?a=1&amp;amp;b=2\">q</a>"),
        "[q](/x?a=1&amp;amp;b=2)"
    );
    assert_eq!(
        md("<a href=\"/search?q=&amp;lt;b&amp;gt;\">x</a>"),
        "[x](/search?q=&amp;lt;b&amp;gt;)"
    );
    // A plain `&` stays as written.
    assert_eq!(md("<a href=\"/x?a=1&amp;b=2\">q</a>"), "[q](/x?a=1&b=2)");
    assert_eq!(
        md("<a href=\"/x?a=1&amp;b=2&amp;c=3\">q</a>"),
        "[q](/x?a=1&b=2&c=3)"
    );
    // Images, titles and reference definitions too.
    assert_eq!(
        md("<img src=\"/i.png?x=1&amp;amp;y=2\" alt=a title=\"&amp;copy; &amp;amp; x&amp;y\">"),
        "![a](/i.png?x=1&amp;amp;y=2 \"&amp;copy; &amp;amp; x&y\")"
    );
    let opts = MarkdownOptions::default().link_style(LinkStyle::Reference);
    assert_eq!(
        parse("<a href=\"/x?a=1&amp;amp;b=2\" title=\"&amp;lt;\">q</a>").to_markdown_with(&opts),
        "[q][1]\n\n[1]: /x?a=1&amp;amp;b=2 \"&amp;lt;\""
    );
}

#[test]
fn strips_soft_hyphens_from_readable_prose_and_links() {
    let dom = parse("<p>soft&shy;hyphen and <a href='/docs'>re&shy;ports</a></p>");
    let opts = MarkdownOptions::default().link_style(LinkStyle::Footer);
    assert_eq!(dom.to_text(), "softhyphen and reports");
    assert_eq!(dom.to_markdown(), "softhyphen and [reports](/docs)");
    assert!(dom.to_markdown_with(&opts).contains("[reports](/docs)"));
}

#[test]
fn preserves_soft_hyphens_in_preformatted_text_and_zero_width_spaces() {
    let dom = parse("<pre>re&shy;cord</pre><p>keep\u{200b}this</p>");
    assert!(dom.to_text().contains("re\u{ad}cord"));
    assert!(dom.to_markdown().contains("re\u{ad}cord"));
    assert!(dom.to_text().contains("keep\u{200b}this"));
}

#[test]
fn preserves_soft_hyphens_in_inline_code_and_escapes_across_removed_spans() {
    let code = parse("<p><code>  re&shy;cord   ok  </code></p>");
    assert_eq!(code.to_text(), "re\u{ad}cord ok");
    assert_eq!(code.to_markdown(), "`re\u{ad}cord ok`");

    let amp = parse("<p>&amp;<span>&shy;</span>amp; and &lt;<span>&shy;</span>div&gt;</p>");
    assert_eq!(amp.to_markdown(), r"\&amp; and \<div>");

    let img_link =
        parse("<a href='/x'><code>re&shy;cord</code> <img src='/im&shy;g' alt='re&shy;ports'></a>");
    assert_eq!(
        img_link.to_markdown(),
        "[`re\u{ad}cord` ![reports](/im\u{ad}g)](/x)"
    );
    let footer =
        img_link.to_markdown_with(&MarkdownOptions::default().link_style(LinkStyle::Footer));
    assert_eq!(
        footer,
        "`re\u{ad}cord` ![reports](/im\u{ad}g) [1]\n\n### Links\n\n1. [`re\u{ad}cord` ![reports](/im\u{ad}g)](/x)"
    );
}

// --- style options (#191) -------------------------------------------------------
//
// Each style was also checked with a CommonMark parser (pulldown-cmark, outside
// this repository): on the page fixtures, the corpus and 20,000 random soups,
// bullets, fences, setext headings and wrapping render to the same HTML as the
// default Markdown, except where the default Markdown itself misparses.

mod style {
    use domq::{HeadingStyle, MarkdownOptions, parse};

    fn with(html: &str, opts: &MarkdownOptions) -> String {
        parse(html).to_markdown_with(opts)
    }

    #[test]
    fn defaults_are_to_markdown() {
        let opts = MarkdownOptions::new();
        for html in [
            include_str!("pages/blog.html"),
            include_str!("pages/docs.html"),
            include_str!("pages/messy.html"),
        ] {
            let dom = parse(html);
            assert_eq!(dom.to_markdown_with(&opts), dom.to_markdown());
            for node in dom.nodes() {
                assert_eq!(node.to_markdown_with(&opts), node.to_markdown());
            }
        }
    }

    #[test]
    fn setext_headings() {
        let opts = MarkdownOptions::new().heading_style(HeadingStyle::Setext);
        assert_eq!(
            with(
                "<h1>One</h1><h2>Two <a href=/x>x</a></h2><h3>Three</h3><h6>Six</h6>",
                &opts
            ),
            "One\n===\n\nTwo [x](/x)\n-----------\n\n### Three\n\n###### Six"
        );
        // The text starts a line: what would read as block syntax is escaped.
        assert_eq!(
            with(
                "<h1>- note</h1><h2>&gt; quote</h2><h1>1. first</h1><h2>+</h2><h1>===</h1><h2>#</h2>",
                &opts
            ),
            "\\- note\n=======\n\n\\> quote\n--------\n\n1\\. first\n=========\n\n\
             \\+\n---\n\n\\===\n====\n\n\\#\n---"
        );
        // A `|` could make the underline a table's delimiter row: ATX.
        assert_eq!(with("<h2>a | b</h2>", &opts), "## a | b");
        // In containers, the underline is indented like the text.
        assert_eq!(
            with(
                "<ul><li><h2>In a list</h2>text</ul><blockquote><h1>Q</h1></blockquote>",
                &opts
            ),
            "- In a list\n  ---------\n\n  text\n\n> Q\n> ===",
        );
        // An empty heading is nothing, as in ATX.
        assert_eq!(with("<h1></h1><p>x</p>", &opts), "x");
        assert_eq!(with("<h1>é</h1>", &opts), "é\n===");
    }

    #[test]
    fn bullets() {
        let html = "<ul><li>a<ul><li>b</ul></ul><ul><li>c</ul><ol><li>d</ol>";
        assert_eq!(
            with(html, &MarkdownOptions::new()),
            "- a\n  - b\n\n* c\n\n1. d"
        );
        assert_eq!(
            with(html, &MarkdownOptions::new().bullet('*')),
            "* a\n  * b\n\n- c\n\n1. d"
        );
        assert_eq!(
            with(html, &MarkdownOptions::new().bullet('+')),
            "+ a\n  + b\n\n- c\n\n1. d"
        );
        // Anything else is `-`.
        assert_eq!(
            with(html, &MarkdownOptions::new().bullet('x')),
            with(html, &MarkdownOptions::new())
        );
        // A thematic break first in an item stays in the item.
        assert_eq!(
            with("<ul><li><hr>x</ul>", &MarkdownOptions::new().bullet('*')),
            "* ---\n\n  x"
        );
    }

    #[test]
    fn emphasis() {
        let opts = MarkdownOptions::new().emphasis('_');
        assert_eq!(
            with(
                "<p><i>a</i> <b>b</b> <b><i>c</i></b> <b>d</b><b>e</b> x_y</p>",
                &opts
            ),
            "_a_ __b__ ___c___ __de__ x_y"
        );
        // Text underscores are still escaped where they could mark emphasis.
        assert_eq!(with("<p><i>_a_</i></p>", &opts), "_\\_a\\__");
        assert_eq!(
            with("<p><i>a</i></p>", &MarkdownOptions::new().emphasis('?')),
            "*a*"
        );
    }

    #[test]
    fn fences() {
        let opts = MarkdownOptions::new().fence('~');
        assert_eq!(
            with("<pre><code class=language-py>x = 1\n</code></pre>", &opts),
            "~~~py\nx = 1\n~~~"
        );
        assert_eq!(
            with("<pre>~~~~\n```</pre>", &opts),
            "~~~~~\n~~~~\n```\n~~~~~"
        );
        // Code spans are always backticks.
        assert_eq!(with("<p><code>a</code></p>", &opts), "`a`");
        assert_eq!(
            with("<pre>x</pre>", &MarkdownOptions::new().fence('"')),
            "```\nx\n```"
        );
    }

    #[test]
    fn skip_tags() {
        let opts = MarkdownOptions::new().skip_tags(["NAV", "aside", "figure"]);
        assert_eq!(
            with(
                "<nav><a href=/>Home</a></nav><h1>T</h1><div>a<aside>ad</aside>b</div>\
                 <figure><img src=x.png alt=x><figcaption>c</figcaption></figure>",
                &opts
            ),
            "# T\n\nab"
        );
        // Skipping wins over keeping, and works inside code too.
        let both = MarkdownOptions::new().skip_tags(["sup"]).keep_tags(["sup"]);
        assert_eq!(
            with("<p>x<sup>2</sup></p><pre>a<sup>b</sup></pre>", &both),
            "x\n\n```\na\n```"
        );
    }

    #[test]
    fn keep_tags() {
        let opts = MarkdownOptions::new().keep_tags(["sup", "kbd", "div", "iframe", "pre"]);
        // Inline: in the line, line breaks as spaces.
        assert_eq!(
            with("<p>x<sup>2</sup> and <kbd>Ctrl\n+ C</kbd></p>", &opts),
            "x<sup>2</sup> and <kbd>Ctrl + C</kbd>"
        );
        // A block: an HTML block of its own, without blank lines, under its
        // container's prefixes.
        assert_eq!(
            with(
                "<p>a</p><div class=x>\n\n<p>in</p>\n\n</div><blockquote><div>q\n\nr</div></blockquote>",
                &opts
            ),
            "a\n\n<div class=\"x\">\n<p>in</p>\n</div>\n\n> <div>q\n> r</div>"
        );
        // Hidden by default but kept; hidden by an attribute is still hidden.
        assert_eq!(
            with("<iframe src=v></iframe><div hidden>no</div>", &opts),
            "<iframe src=\"v\"></iframe>"
        );
        // A `<pre>` ends at its end tag, so it keeps its blank lines.
        assert_eq!(with("<pre>a\n\nb</pre>", &opts), "<pre>a\n\nb</pre>");
        // In a heading or a table cell: inline.
        assert_eq!(
            with(
                "<h2>H<div>d</div></h2><table><tr><td><div>c|d</div></table>",
                &opts
            ),
            "## H <div>d</div>\n\n| <div>c\\|d</div> |\n| --- |"
        );
        // Inside code, elements are its text.
        assert_eq!(
            with("<pre>a<sup>2</sup></pre>", &opts),
            "<pre>a<sup>2</sup></pre>"
        );
        assert_eq!(with("<p><code>a<sup>2</sup></code></p>", &opts), "`a2`");
    }

    #[test]
    fn wrap() {
        let opts = MarkdownOptions::new().wrap(10);
        assert_eq!(
            with("<p>aaa bbb ccc ddd eee</p><p>f</p>", &opts),
            "aaa bbb\nccc ddd\neee\n\nf"
        );
        // Continuation lines are escaped where a word would start a block.
        assert_eq!(
            with(
                "<p>aaaaaaaaa - bbbbbbbbb 1. ccccccccc # ddddddddd &gt; eeeeeeeee ===</p>",
                &opts
            ),
            "aaaaaaaaa\n\\-\nbbbbbbbbb\n1\\.\nccccccccc\n\\#\nddddddddd\n\\>\neeeeeeeee\n\\==="
        );
        // Markers stay with their words; a link's text is not broken; a long
        // word has a line of its own.
        assert_eq!(
            with(
                "<p>xx <b>bold words</b> <a href=/l>a long link text</a> https://example.com/long/path z</p>",
                &opts
            ),
            "xx **bold\nwords** [a long link text](/l)\nhttps://example.com/long/path\nz"
        );
        // Lists and quotes count their indentation; a hard break restarts
        // the count.
        assert_eq!(
            with(
                "<ul><li>aaa bbb ccc</ul><blockquote>ddd eee fff</blockquote>",
                &opts
            ),
            "- aaa bbb\n  ccc\n\n> ddd eee\n> fff"
        );
        assert_eq!(
            with("<p>aaaaaaaa<br>bb cc dd ee</p>", &opts),
            "aaaaaaaa\\\nbb cc dd\nee"
        );
        // Headings, tables and code are never wrapped.
        let kept = "<h2>one two three four</h2><table><tr><td>one two three four</table>\
                    <pre>one two three four</pre>";
        assert_eq!(with(kept, &opts), parse(kept).to_markdown());
        // 0 does not wrap.
        assert_eq!(MarkdownOptions::new().wrap(0).wrap, None);
    }

    #[test]
    fn wrap_with_link_styles_and_minimal() {
        use domq::LinkStyle;
        let html =
            "<p>See the <a href=/a>first link</a> and the <a href=/b>second one</a> here.</p>";
        let footer = MarkdownOptions::new()
            .wrap(12)
            .link_style(LinkStyle::Footer);
        assert_eq!(
            with(html, &footer),
            "See the\nfirst link [1]\nand the\nsecond one [2]\nhere.\n\n### Links\n\n1. [first link](/a)\n2. [second one](/b)"
        );
        let llm = MarkdownOptions::llm().wrap(12);
        assert_eq!(
            with(
                "<p>Read <a href='https://x.io'>https://x.io</a> now and then</p>",
                &llm
            ),
            "Read\nhttps://x.io\nnow and then"
        );
    }

    #[test]
    fn chunks_use_atx_headings_and_backtick_fences() {
        let opts = MarkdownOptions::new()
            .heading_style(HeadingStyle::Setext)
            .fence('~')
            .bullet('+');
        let dom = parse("<h1>Guide</h1><ul><li>a</ul><pre>x</pre>");
        let chunks = dom.to_markdown_chunks_with(1000, &opts);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].heading_path, ["Guide"]);
        assert_eq!(chunks[0].markdown, "# Guide\n\n+ a\n\n```\nx\n```");
    }

    #[test]
    fn wrap_stays_linear() {
        // One long paragraph, wrapped wide and narrow.
        let html = format!("<p>{}</p>", "word ".repeat(200_000));
        for width in [usize::MAX, 80, 1] {
            let start = std::time::Instant::now();
            let md = with(&html, &MarkdownOptions::new().wrap(width));
            assert!(
                start.elapsed().as_secs() < 5,
                "{width}: {:?}",
                start.elapsed()
            );
            assert_eq!(md.matches("word").count(), 200_000);
        }
    }
}
