//! Reader mode in one call (`Dom::article`): confidence, title, byline, date,
//! excerpt, language, word count and reading time, on the realistic pages in
//! `tests/pages/reader/` and on focused cases.

use domq::parse;

fn page(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/pages/reader/{name}.html",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

// --- fixture pages -----------------------------------------------------------

#[test]
fn blog_post_with_comments() {
    let dom = parse(&page("blog-comments"));
    let a = dom.article().unwrap();
    assert_eq!(a.node.unwrap().attr("class"), Some("entry-content"));
    assert_eq!(a.node.map(|n| n.id()), dom.main_content().map(|n| n.id()));
    // The JSON-LD headline and author; `article:published_time`.
    assert_eq!(
        a.title.as_deref(),
        Some("Why we rewrote the importer in Rust")
    );
    assert_eq!(a.byline.as_deref(), Some("Maya Lindqvist"));
    assert_eq!(a.published.as_deref(), Some("2026-03-14T09:30:00+00:00"));
    assert_eq!(a.lang.as_deref(), Some("en-GB"));
    assert_eq!(
        a.excerpt.as_deref(),
        Some("Three months, one importer, and what changed when the hot path stopped allocating.")
    );
    assert_eq!(a.metadata.site_name.as_deref(), Some("Field Notes"));
    assert_eq!((a.word_count, a.reading_minutes), (384, 2));
    assert_eq!(a.reasons, ["paragraphs"]);
    assert!(
        a.confidence > 0.85 && a.is_probably_readable(),
        "{}",
        a.confidence
    );
}

#[test]
fn news_article() {
    let dom = parse(&page("news"));
    let a = dom.article().unwrap();
    assert_eq!(a.node.unwrap().tag_name(), Some("article"));
    assert_eq!(
        a.title.as_deref(),
        Some("City council approves night-bus pilot")
    );
    assert_eq!(a.byline.as_deref(), Some("Lena Okafor"));
    assert_eq!(a.published.as_deref(), Some("2026-04-02T18:15:00Z"));
    assert_eq!(a.reasons, ["article-element"]);
    assert!(a.is_probably_readable());
}

#[test]
fn documentation_page() {
    let dom = parse(&page("docs"));
    let a = dom.article().unwrap();
    assert_eq!(a.node.unwrap().tag_name(), Some("main"));
    assert_eq!(a.title.as_deref(), Some("Connection pooling"));
    assert_eq!(a.byline, None);
    assert_eq!(a.reasons, ["main-element"]);
    assert!(a.is_probably_readable());
}

#[test]
fn listing_page_is_not_readable() {
    // A shop category: product cards (links) and a newsletter notice.
    let dom = parse(&page("listing"));
    let a = dom.article().unwrap();
    assert!(
        a.confidence < 0.5 && !a.is_probably_readable(),
        "{}",
        a.confidence
    );
    for reason in ["paragraphs", "few-paragraphs", "links", "widened"] {
        assert!(a.reasons.contains(&reason), "{reason} in {:?}", a.reasons);
    }
}

#[test]
fn nothing_to_read() {
    assert!(parse(&page("garbage")).article().is_none());
    assert!(parse("").article().is_none());
    assert!(
        parse("<nav><a href=/>Home</a> <a href=/b>Blog</a></nav>")
            .article()
            .is_none()
    );
}

#[test]
fn document_that_is_the_content() {
    let dom = parse(
        "<p>An arena stores every node in one vector, and links them by index.</p>\
         <p>Traversal is cheap, removal is a flag, and nothing is reference-counted.</p>",
    );
    let a = dom.article().unwrap();
    assert!(a.node.is_none());
    assert_eq!(a.reasons.first(), Some(&"document"));
    assert_eq!(a.word_count, 24);
    assert!(a.excerpt.unwrap().starts_with("An arena stores"));
}

// --- confidence ----------------------------------------------------------------

#[test]
fn confidence_rewards_long_paragraph_text() {
    let body = |paragraphs: usize| {
        format!(
            "<body><nav><a href=/>Home</a></nav><article><h1>Notes</h1>{}</article></body>",
            "<p>A paragraph of the article, with a comma, long enough to count as one.</p>"
                .repeat(paragraphs)
        )
    };
    let (short, long) = (parse(&body(1)), parse(&body(30)));
    let (short, long) = (short.article().unwrap(), long.article().unwrap());
    assert!(short.reasons.contains(&"short"));
    assert!(!long.reasons.contains(&"short"));
    assert!(long.confidence > short.confidence);
    assert!(long.confidence > 0.9, "{}", long.confidence);
}

#[test]
fn confidence_penalises_boilerplate_content() {
    // The only paragraphs are in a sidebar: found, but doubtful.
    let dom = parse(&format!(
        "<body><aside class=sidebar>{}</aside></body>",
        "<p>About this site: notes on small, boring and reliable software.</p>".repeat(3)
    ));
    let a = dom.article().unwrap();
    assert_eq!(a.reasons.first(), Some(&"boilerplate-paragraphs"));
    assert!(a.reasons.contains(&"boilerplate"));
    assert!(!a.is_probably_readable(), "{}", a.confidence);
}

// --- title -----------------------------------------------------------------------

fn title(head: &str) -> Option<String> {
    let html = format!(
        "<html><head>{head}</head><body><article><p>{}</p></article></body></html>",
        "Enough text for the article to be found by reader mode. ".repeat(4)
    );
    parse(&html).article().unwrap().title
}

#[test]
fn title_drops_the_site_name() {
    let site = r#"<meta property="og:site_name" content="Field Notes">"#;
    for t in [
        "Arena trees | Field Notes",
        "Arena trees – Field Notes",
        "Arena trees — field notes",
        "Arena trees · Field Notes",
        "Field Notes: Arena trees",
        "Field Notes | Arena trees",
    ] {
        assert_eq!(
            title(&format!("<title>{t}</title>{site}")).as_deref(),
            Some("Arena trees"),
            "{t}"
        );
    }
    // `og:title` comes first, and loses the site name too.
    assert_eq!(
        title(&format!(
            r#"<title>Home</title>{site}<meta property="og:title" content="Arena trees | Field Notes">"#
        ))
        .as_deref(),
        Some("Arena trees")
    );
    // A title that is only the site name stays.
    assert_eq!(
        title(&format!("<title>Field Notes</title>{site}")).as_deref(),
        Some("Field Notes")
    );
}

#[test]
fn title_without_a_known_site_name() {
    // Readability's rule: what follows the last separator goes...
    assert_eq!(
        title("<title>Why we rewrote the importer in Rust - Some Blog</title>").as_deref(),
        Some("Why we rewrote the importer in Rust")
    );
    // ...unless too little would be left.
    assert_eq!(
        title("<title>Release notes | Example</title>").as_deref(),
        Some("Release notes | Example")
    );
    assert_eq!(
        title("<title>Spider-Man: Homecoming review</title>").as_deref(),
        Some("Spider-Man: Homecoming review")
    );
    assert_eq!(title("").as_deref(), None);
}

#[test]
fn title_from_json_ld_and_headings() {
    // A JSON-LD headline that is not the page's title is a description.
    let wiki = r#"<title>New Zealand - Wikipedia</title>
        <script type="application/ld+json">{"@type":"Article","name":"New Zealand",
        "headline":"constitutional monarchy in Oceania"}</script>"#;
    let html = format!(
        "<html><head>{wiki}</head><body><h1>New Zealand</h1><article><p>{}</p></article></body></html>",
        "New Zealand is an island country in the southwestern Pacific Ocean. ".repeat(4)
    );
    assert_eq!(
        parse(&html).article().unwrap().title.as_deref(),
        Some("New Zealand")
    );
    // One that is, wins.
    let news = r#"<title>Council approves pilot - The Paper</title>
        <script type="application/ld+json">{"@type":"NewsArticle","headline":"Council approves pilot"}</script>"#;
    assert_eq!(title(news).as_deref(), Some("Council approves pilot"));
}

// --- byline ----------------------------------------------------------------------

fn byline(body: &str) -> Option<String> {
    let html = format!(
        "<html><body class='single has-sidebar'><article>{body}<p>{}</p></article>\
         <div id=comments><div class=comment-author>Spammer</div></div></body></html>",
        "Enough text for the article to be found by reader mode. ".repeat(4)
    );
    parse(&html).article().unwrap().byline
}

#[test]
fn byline_from_markup_and_text() {
    for (body, expected) in [
        (
            r#"<p class="byline">By Maya Lindqvist</p>"#,
            Some("Maya Lindqvist"),
        ),
        (
            r#"<span class="author">BY JANE DOE</span>"#,
            Some("JANE DOE"),
        ),
        (
            r#"<a rel="author" href="/u/ada">Ada Lovelace</a>"#,
            Some("Ada Lovelace"),
        ),
        (
            r#"<div itemprop="author" itemscope><img src=a.png><span itemprop="name">Grace Hopper</span> wrote this</div>"#,
            Some("Grace Hopper"),
        ),
        (
            "<p>By Jane Doe and John Roe</p>",
            Some("Jane Doe and John Roe"),
        ),
        ("<p>By <a href=/jane>Jane Doe</a></p>", Some("Jane Doe")),
        // Not a byline: lower case after "By", or too long.
        ("<p>By the way, this is not a name.</p>", None),
        (&format!("<p class=byline>{}</p>", "x ".repeat(80)), None),
        // A comment's author is not the article's.
        ("", None),
    ] {
        assert_eq!(byline(body).as_deref(), expected, "{body}");
    }
}

#[test]
fn byline_prefers_metadata_unless_it_is_a_url() {
    let html = |author: &str| {
        format!(
            r#"<html><head><meta name="author" content="{author}"></head><body><article>
            <p class=byline>By Page Byline</p><p>{}</p></article></body></html>"#,
            "Enough text for the article to be found by reader mode. ".repeat(4)
        )
    };
    let byline = |author: &str| parse(&html(author)).article().unwrap().byline;
    assert_eq!(byline("Meta Author").as_deref(), Some("Meta Author"));
    assert_eq!(
        byline("https://example.com/u/meta").as_deref(),
        Some("Page Byline")
    );
    assert_eq!(
        byline("Bradley Kuhn (https://ebb.org/bkuhn/)").as_deref(),
        Some("Bradley Kuhn (https://ebb.org/bkuhn/)")
    );
}

#[test]
fn byline_and_date_are_not_read_from_navigation_or_after_the_content() {
    let dom = parse(&format!(
        "<body><nav><span class=author>Nav Author</span><time datetime=2001-01-01>old</time></nav>\
         <article><p>{}</p></article>\
         <div class=related><p class=byline>By Related Author</p><time datetime=2002-02-02>x</time></div></body>",
        "Enough text for the article to be found by reader mode. ".repeat(4)
    ));
    let a = dom.article().unwrap();
    assert_eq!((a.byline, a.published), (None, None));

    let dom = parse(&format!(
        "<body><div class=meta>Posted <time datetime=2026-05-01>1 May</time></div>\
         <div class=post><p>{}</p></div></body>",
        "Enough text for the article to be found by reader mode. ".repeat(4)
    ));
    assert_eq!(
        dom.article().unwrap().published.as_deref(),
        Some("2026-05-01")
    );
}

// --- language, excerpt, words ----------------------------------------------------

#[test]
fn language_of_the_content() {
    let text = "Genug Text, damit der Lesemodus den Artikel findet und nimmt. ".repeat(4);
    let dom = parse(&format!(
        "<html lang=en><body><article lang=de><p>{text}</p></article></body></html>"
    ));
    assert_eq!(dom.article().unwrap().lang.as_deref(), Some("de"));
    let dom = parse(&format!(
        "<html><head><meta http-equiv=content-language content=fr></head><body><article><p>{text}</p></article></body></html>"
    ));
    assert_eq!(dom.article().unwrap().lang.as_deref(), Some("fr"));
}

#[test]
fn excerpt_skips_short_paragraphs() {
    let dom = parse(&format!(
        "<article><p>Updated at noon</p><p>{}</p></article>",
        "The first real paragraph of the article, long enough to summarise it. ".repeat(3)
    ));
    let excerpt = dom.article().unwrap().excerpt.unwrap();
    assert!(excerpt.starts_with("The first real paragraph"), "{excerpt}");
}

#[test]
fn word_count_and_reading_time() {
    let article = |words: usize| {
        let html = format!("<article><p>{}</p></article>", "word ".repeat(words));
        let dom = parse(&html);
        let a = dom.article().unwrap();
        (a.word_count, a.reading_minutes)
    };
    assert_eq!(article(30), (30, 1));
    assert_eq!(article(238), (238, 1));
    assert_eq!(article(239), (239, 2));
    assert_eq!(article(1000), (1000, 5));
    // Each CJK character counts as a word.
    let dom = parse(&format!(
        "<article><p>{}</p></article>",
        "日本語の文章です。".repeat(10)
    ));
    assert_eq!(dom.article().unwrap().word_count, 80);
}
