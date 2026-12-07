# Edit HTML and write it back

A parsed `Dom` can be rewritten in place and serialized back to HTML. Nodes
are addressed by `NodeId` (`node.id()`); removing a node detaches it, so ids
stay valid.

```rust
# extern crate domq;
let mut dom = domq::parse(r#"<div id="post"><p class="ad">Buy!</p><p>Text <b>bold</b></p>
  <a href="/x">link</a></div>"#);

// Remove every ad.
assert_eq!(dom.remove_matching(".ad"), 1);

// Rewrite attributes and text, rename and wrap elements.
let link = dom.select_first("a").unwrap().id();
dom.set_attr(link, "rel", "nofollow");
let b = dom.select_first("b").unwrap().id();
dom.rename(b, "strong");

// Insert parsed HTML.
let post = dom.find_by_id("post").unwrap().id();
dom.append_html(post, "<footer>Updated</footer>");

assert_eq!(
    dom.to_html(),
    "<div id=\"post\"><p>Text <strong>bold</strong></p>\n  \
     <a href=\"/x\" rel=\"nofollow\">link</a><footer>Updated</footer></div>"
);
```

Also available: `remove_attr`, `remove_attrs`, `remove_all_attrs`,
`retain_attrs` (an allow-list), `set_text`, `create_element`, `create_text`,
`wrap`, `unwrap`, `prepend_html`, `insert_html_before`, `insert_html_after`
and `replace_with_html` (the DOM's `outerHTML = …`).

`select` borrows the document, so editing every match means collecting the
ids first. Two methods do that for you: `remove_matching(selector)` removes
every match, and `strip_tags(selector)` unwraps every match, keeping its
children. Both return how many elements matched:

```rust
# extern crate domq;
let mut dom = domq::parse(
    r#"<p><font color=red>Big</font> <span class=x>sale</span><script>t()</script></p>"#,
);
assert_eq!(dom.remove_matching("script"), 1);
assert_eq!(dom.strip_tags("font, span"), 2);
let p = dom.select_first("p").unwrap();
let (p, inner) = (p.id(), p.inner_html());
dom.replace_with_html(p, &format!("<h2>{inner}!</h2>"));
assert_eq!(dom.to_html(), "<h2>Big sale!</h2>");
```

For anything else (`set_attr` on every link, say), collect the ids:
`let ids: Vec<_> = dom.select("a").map(|n| n.id()).collect();`.

Every URL in a document — `href`, `src`, `srcset`, `action`, `ping`, CSS
`url()` in `style`, a meta refresh and the rest — is edited in one pass:
`absolutize_urls(base)` resolves them against the page URL (and its `<base
href>`), `strip_tracking_params()` drops `utm_*`, `gclid`, `fbclid` and the
like, and `rewrite_urls` hands each URL to a closure. Each returns how many
attribute values changed:

```rust
# extern crate domq;
let mut dom = domq::parse(
    r#"<a href="/pricing?utm_source=news">Pricing</a> <img src="hero.png" srcset="hero@2x.png 2x">"#,
);
dom.absolutize_urls(Some("https://example.com/blog/"));
dom.strip_tracking_params();
// Ask for WebP images instead; `None` leaves a URL as it is.
dom.rewrite_urls(|url| {
    url.strip_suffix(".png").map(|stem| format!("{stem}.webp"))
});
assert_eq!(
    dom.to_html(),
    r#"<a href="https://example.com/pricing">Pricing</a> <img src="https://example.com/blog/hero.webp" srcset="https://example.com/blog/hero@2x.webp 2x">"#
);
```

Nodes move with `append_child`, `prepend_child`, `insert_before`,
`insert_after`, `append_root` (to the end of the top level) and
`replace_with`. The node may come from anywhere: a created node, a removed
one, or one elsewhere in the document. Each returns `false` and changes
nothing when the move is impossible, such as putting a node inside itself:

```rust
# extern crate domq;
let mut dom = domq::parse("<h1>Title</h1><p>Body <span>old</span></p><hr>");
let h1 = dom.find_by_tag("h1").next().unwrap().id();
let hr = dom.find_by_tag("hr").next().unwrap().id();
assert!(dom.insert_after(h1, hr));

let span = dom.find_by_tag("span").next().unwrap().id();
let em = dom.create_element("em").unwrap();
let text = dom.create_text("new");
dom.append_child(em, text);
assert!(dom.replace_with(span, em));

let p = dom.find_by_tag("p").next().unwrap().id();
assert!(!dom.append_child(em, p)); // <p> contains <em>: refused
assert_eq!(dom.to_html(), "<h1>Title</h1><hr><p>Body <em>new</em></p>");
```

Serialization: `dom.to_html()` (the repaired document: every element closed
and properly nested), `node.outer_html()` and `node.inner_html()`,
`dom.to_json()` for a JSON tree. Text inside `<script>`, `<style>` and other
raw-text elements is written so it cannot close its element early.

From the shell, `domq -r 'script, .ad' -p` removes nodes and pretty-prints the
rest. A complete cleaning pass (remove, absolute URLs, strip attributes, round
trip) is in [Clean HTML before storing it](clean-html.md).
