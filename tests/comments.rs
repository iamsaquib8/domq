//! Comments and replies (`Dom::comments`) on fixtures from the major comment
//! systems (`tests/pages/comments/`) and on focused cases.

use domq::{Comment, parse};

fn page(path: &str) -> String {
    std::fs::read_to_string(format!("{}/tests/pages/{path}", env!("CARGO_MANIFEST_DIR")))
        .expect("fixture")
}

/// (author, published, depth, parent, text) of each comment.
type Row<'s> = (
    Option<&'s str>,
    Option<&'s str>,
    usize,
    Option<usize>,
    &'s str,
);

fn rows<'c>(comments: &'c [Comment<'_>]) -> Vec<Row<'c>> {
    comments
        .iter()
        .map(|c| {
            (
                c.author.as_deref(),
                c.published.as_deref(),
                c.depth,
                c.parent,
                c.text.as_str(),
            )
        })
        .collect()
}

// --- comment systems ---------------------------------------------------------

#[test]
fn wordpress_threaded_comments() {
    let dom = parse(&page("comments/wordpress.html"));
    let comments = dom.comments();
    assert_eq!(
        rows(&comments),
        [
            (
                Some("Tomasz"),
                Some("2026-02-03T08:15:22+00:00"),
                0,
                None,
                "Does the two-points-a-bake rule hold for spelt? Mine goes slack long before \
                 eighty percent."
            ),
            (
                Some("Inés Moreau"),
                Some("2026-02-03T09:02:10+00:00"),
                1,
                Some(0),
                "No: spelt gluten is weaker, so stop around seventy-two and lean on folds instead."
            ),
            (
                Some("Tomasz"),
                Some("2026-02-04T19:40:00+00:00"),
                2,
                Some(1),
                "Seventy-two with four sets of folds worked. Thank you!"
            ),
            (
                Some("Priya"),
                Some("2026-02-06T12:00:00+00:00"),
                0,
                None,
                "The rye note saved my weekend loaf."
            ),
        ]
    );
    assert_eq!(comments[0].node.attr("id"), Some("comment-1201"));
    // Not comments: the code comment in the article, the comment-count link,
    // the reply form's `#comment` textarea.
    // The article and its comments are separate documents.
    let main = dom.main_content().unwrap().to_text();
    assert!(
        main.contains("Hydration is the weight") && !main.contains("spelt"),
        "{main}"
    );
}

#[test]
fn disqus_thread() {
    let dom = parse(&page("comments/disqus.html"));
    assert_eq!(
        rows(&dom.comments()),
        [
            (
                Some("Kenji Murata"),
                Some("Tuesday, March 10, 2026 6:12 PM"),
                0,
                None,
                "The second chart is mislabelled: the blue line is the 2025 figure, not 2024."
            ),
            (
                Some("News Desk"),
                Some("Tuesday, March 10, 2026 7:05 PM"),
                1,
                Some(0),
                "Thanks, fixed."
            ),
            (
                Some("Guest"),
                Some("Tuesday, March 10, 2026 8:30 PM"),
                0,
                None,
                "Great piece, more like this please."
            ),
        ]
    );
}

#[test]
fn discourse_topic_replies() {
    // The first post is the topic (a DiscussionForumPosting), not a comment.
    let dom = parse(&page("comments/discourse.html"));
    assert_eq!(
        rows(&dom.comments()),
        [
            (
                Some("alice"),
                Some("2026-01-12T11:30:00Z"),
                0,
                None,
                "An arena wins on both: one allocation for the nodes, and indices are smaller \
                 than pointers. Removal becomes a flag."
            ),
            (
                Some("bob"),
                Some("2026-01-13T08:05:00Z"),
                0,
                None,
                "Watch out for stale indices after removal; a generation counter per slot \
                 catches them."
            ),
        ]
    );
}

#[test]
fn xenforo_thread_posts() {
    // Every post of a thread, the first one too; no signatures.
    let dom = parse(&page("comments/xenforo.html"));
    let comments = dom.comments();
    assert_eq!(
        rows(&comments),
        [
            (
                Some("Derigriff"),
                Some("2020-09-18T07:16:07-0500"),
                0,
                None,
                "My 125 litre tank arrived last week and the hardscape is in. How long should I \
                 wait before adding plants and fish?"
            ),
            (
                Some("PheonixKingZ"),
                Some("2020-09-18T07:58:51-0500"),
                0,
                None,
                "Plant first: plants help the cycle along. Wait for ammonia and nitrite to read \
                 zero before any fish go in."
            ),
        ]
    );
    assert_eq!(comments[1].node.tag_name(), Some("article"));
}

#[test]
fn stack_exchange_answers_and_comments() {
    let dom = parse(&page("comments/stackexchange.html"));
    let comments = dom.comments();
    assert_eq!(
        rows(&comments),
        [
            // A comment on the question (the page's article).
            (
                Some("slotwatcher"),
                Some("2026-01-20 09:20:41Z"),
                0,
                None,
                "Are you reusing freed slots?"
            ),
            (
                Some("genidx"),
                Some("2026-01-20 10:02:00Z"),
                0,
                None,
                "Store a generation number with each slot and in each index. Removing a node \
                 bumps the slot's generation, so an old index no longer matches and lookups \
                 fail instead of returning the new node."
            ),
            // A comment on the answer.
            (
                Some("slotwatcher"),
                Some("2026-01-20 10:10:00Z"),
                1,
                Some(1),
                "This is what slotmap does, for reference."
            ),
        ]
    );
    assert_eq!(comments[1].node.attr("id"), Some("answer-7002"));
}

#[test]
fn microformats_responses() {
    let dom = parse(&page("comments/microformats.html"));
    assert_eq!(
        rows(&dom.comments()),
        [
            (
                Some("Kim"),
                Some("2026-03-23T09:12:00+00:00"),
                0,
                None,
                "Static builds are underrated. What generator did you pick?"
            ),
            (
                Some("Lee"),
                None,
                0,
                None,
                "Congrats on fixing the feed, my reader picked it up again."
            ),
        ]
    );
}

#[test]
fn flat_list_with_depth_classes() {
    // The reader-mode fixture: WordPress markup with the reply flat in the
    // list, its depth only in a `depth-2` class.
    let dom = parse(&page("reader/blog-comments.html"));
    let comments = dom.comments();
    let summary: Vec<(Option<&str>, usize, Option<usize>)> = comments
        .iter()
        .map(|c| (c.author.as_deref(), c.depth, c.parent))
        .collect();
    assert_eq!(
        summary,
        [
            (Some("Jonas"), 0, None),
            (Some("Priya"), 0, None),
            (Some("Maya Lindqvist"), 1, Some(1)),
        ]
    );
    assert!(comments[0].text.starts_with("Great write-up."));
}

// --- what is not a comment -------------------------------------------------

#[test]
fn not_comments() {
    for html in [
        // Code comments from a syntax highlighter, a comment count link.
        "<pre><code><span class='token comment'>// set up</span>\nlet x = 1;</code></pre>",
        "<p><a class=comment href='#comments'>3 comments</a></p>",
        // The comment form.
        "<form id=commentform class=comment-form><textarea id=comment name=comment></textarea>\
         <input type=submit value='Post Comment'></form>",
        // A `comment` class outside a comment section, with no author or date.
        "<div class=comment>Editor's note: updated in March.</div>",
        // Hidden comments, and one with no text.
        "<div id=comments><div class=comment hidden><b class=fn>A</b> Hidden text</div>\
         <template><div class=comment><b class=fn>B</b> In a template</div></template>\
         <div class=comment><b class=fn>C</b></div></div>",
        "",
    ] {
        assert!(parse(html).comments().is_empty(), "{html}");
    }
}

#[test]
fn a_comment_part_is_not_a_reply() {
    // Hacker News: the text box is classed `comment` inside the row that is
    // the comment; without an author or date of its own it is its text.
    let dom = parse(
        "<table><tr class='athing comtr' id=4101><td>\
           <span class=comhead><a class=hnuser href='user?id=pg'>pg</a> \
           <span class=age title='2026-03-01T10:00:00'><a href='item?id=4101'>2 hours ago</a></span></span>\
           <div class=comment><div class='commtext c00'>Arenas are underrated.</div>\
           <div class=reply><a href='reply?id=4101'>reply</a></div></div>\
         </td></tr></table>",
    );
    assert_eq!(
        rows(&dom.comments()),
        [(
            Some("pg"),
            Some("2026-03-01T10:00:00"),
            0,
            None,
            "Arenas are underrated."
        )]
    );
}

#[test]
fn text_without_a_text_element() {
    // Drupal-style markup with no text class: the comment's own text,
    // without its author line, actions, avatar and replies.
    let dom = parse(
        "<section class=comments><article class='comment js-comment'>\
           <footer><img class=avatar src=a.png alt=''><span class=username>Rae</span>\
           <time datetime=2026-04-01>1 April</time></footer>\
           <p>First, the text.</p><p>Then more of it.</p>\
           <ul class=links><li class=reply><a href=/reply>Reply</a></li></ul>\
           <div class=indented><article class='comment js-comment'><span class=username>Sol</span>\
           <p>A reply.</p></article></div>\
         </article></section>",
    );
    assert_eq!(
        rows(&dom.comments()),
        [
            (
                Some("Rae"),
                Some("2026-04-01"),
                0,
                None,
                "First, the text. Then more of it."
            ),
            (Some("Sol"), None, 1, Some(0), "A reply."),
        ]
    );
}

#[test]
fn aria_level_depth_in_a_flat_list() {
    let dom = parse(
        "<div id=comments>\
         <div class=comment aria-level=1><b class=fn>A</b><p class=comment-content>One</p></div>\
         <div class=comment aria-level=2><b class=fn>B</b><p class=comment-content>Two</p></div>\
         <div class=comment aria-level=3><b class=fn>C</b><p class=comment-content>Three</p></div>\
         <div class=comment aria-level=2><b class=fn>D</b><p class=comment-content>Four</p></div>\
         </div>",
    );
    let tree: Vec<(usize, Option<usize>)> =
        dom.comments().iter().map(|c| (c.depth, c.parent)).collect();
    assert_eq!(tree, [(0, None), (1, Some(0)), (2, Some(1)), (1, Some(0))]);
}

#[test]
fn deep_and_wide_threads_stay_linear() {
    // Replies nested 20,000 deep, and 20,000 comments side by side.
    let deep = format!(
        "<div id=comments>{}{}</div>",
        "<div class=comment><b class=fn>x</b><p class=comment-content>reply</p>".repeat(20_000),
        "</div>".repeat(20_000)
    );
    let dom = parse(&deep);
    let comments = dom.comments();
    assert_eq!(comments.len(), 20_000);
    assert_eq!(
        comments.last().map(|c| (c.depth, c.parent)),
        Some((19_999, Some(19_998)))
    );
    let wide = format!(
        "<ol class=comment-list>{}</ol>",
        "<li class=comment><b class=fn>y</b> said something</li>".repeat(20_000)
    );
    assert_eq!(parse(&wide).comments().len(), 20_000);
}
