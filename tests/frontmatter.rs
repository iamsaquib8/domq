//! Markdown documents with YAML frontmatter (`to_markdown_document`).
//!
//! The YAML is checked two ways: by a decoder for the double-quoted scalars
//! domq writes (always), and by a real YAML parser, Ruby's Psych (libyaml),
//! when `ruby` is on the `PATH` (it is on GitHub's runners). The crate takes
//! no YAML dependency, not even a dev one.
#![cfg(feature = "markdown")]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::{Command, Stdio};

use domq::{MarkdownOptions, Metadata, parse};

/// Values YAML would read as something else, or not at all, if written
/// plainly.
const TRICKY: &[&str] = &[
    "Notes: a title with a colon",
    "key: value",
    "\"quoted\" and 'single'",
    "# not a comment",
    "a # mid-line hash",
    "- leading dash",
    "? leading question mark",
    "* leading star",
    "& anchor",
    "! tag",
    "!!str tagged",
    "*alias",
    "% directive",
    "@ at sign",
    "` backtick",
    "| literal",
    "> folded",
    "[flow, seq]",
    "{flow: map}",
    "yes",
    "no",
    "No",
    "on",
    "off",
    "true",
    "null",
    "~",
    "123",
    "1.5e3",
    "0x1F",
    "0o17",
    "012",
    ".inf",
    "-.nan",
    "2026-11-30",
    "12:30:45",
    "---",
    "...",
    "line one\nline two",
    "trailing newline\n",
    "\ttab and\r\ncrlf",
    "back\\slash \\n not a newline",
    "control \u{1} \u{1b} \u{7f} \u{85} chars",
    "separators \u{2028} \u{2029}",
    "byte order mark \u{feff} here",
    "  leading and trailing spaces  ",
    "é, 日本語, Ελληνικά, עברית, 🦀",
    "noncharacters \u{fffe}\u{ffff}",
];

/// The frontmatter's lines, between the `---` delimiters.
fn frontmatter(doc: &str) -> &str {
    let rest = doc.strip_prefix("---\n").expect("starts with ---");
    let end = rest.find("\n---").expect("closing ---");
    &rest[..end]
}

/// Decode one double-quoted YAML scalar, as YAML defines the escapes domq
/// writes.
fn decode(quoted: &str) -> String {
    let inner = quoted
        .strip_prefix('"')
        .and_then(|q| q.strip_suffix('"'))
        .unwrap_or_else(|| panic!("not double-quoted: {quoted}"));
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).expect("hex");
                    out.push(char::from_u32(code).expect("scalar value"));
                }
                other => panic!("unexpected escape {other:?} in {quoted}"),
            },
            '"' => panic!("unescaped quote in {quoted}"),
            c => {
                assert!(
                    !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}'),
                    "unescaped {c:?} in {quoted}"
                );
                out.push(c);
            }
        }
    }
    out
}

/// A parsed frontmatter value: a string, a list of strings or a number.
#[derive(Debug, PartialEq)]
enum Value {
    Str(String),
    List(Vec<String>),
    Int(u64),
}

/// The frontmatter as domq writes it: `key: "string"`, `key: 123`, or `key:`
/// followed by `  - "item"` lines.
fn read(doc: &str) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    let mut list: Option<(String, Vec<String>)> = None;
    for line in frontmatter(doc).lines() {
        if let Some(item) = line.strip_prefix("  - ") {
            list.as_mut().expect("item in a list").1.push(decode(item));
            continue;
        }
        if let Some((key, items)) = list.take() {
            map.insert(key, Value::List(items));
        }
        let (key, value) = line.split_once(':').expect("key: value");
        let value = value.strip_prefix(' ').unwrap_or(value);
        if value.is_empty() {
            list = Some((key.to_string(), Vec::new()));
        } else if value.starts_with('"') {
            map.insert(key.to_string(), Value::Str(decode(value)));
        } else {
            map.insert(key.to_string(), Value::Int(value.parse().expect("integer")));
        }
    }
    if let Some((key, items)) = list {
        map.insert(key, Value::List(items));
    }
    map
}

/// The frontmatter read by Ruby's YAML parser (Psych, on libyaml) and
/// written back as JSON; `None` when Ruby is not installed.
fn ruby_yaml(doc: &str) -> Option<serde_json::Value> {
    let script = "require 'yaml'; require 'json'; \
                  STDOUT.write(JSON.generate(YAML.safe_load(STDIN.read)))";
    let mut child = Command::new("ruby")
        .args(["-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let yaml = frontmatter(doc).to_string();
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(yaml.as_bytes())
        .expect("write");
    let out = child.wait_with_output().expect("ruby");
    assert!(
        out.status.success(),
        "ruby could not parse:\n{yaml}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(serde_json::from_slice(&out.stdout).expect("JSON from ruby"))
}

fn tricky_metadata() -> Metadata {
    let mut meta = Metadata::default();
    meta.title = Some(TRICKY.join(" | "));
    meta.canonical = Some("https://example.com/a?b=1&c=d#e: f".into());
    meta.author = Some("- Ada, \"the\" #1".into());
    meta.published = Some("2026-11-30T12:00:00Z".into());
    meta.description = Some("multi\nline: description\n\nwith a blank line".into());
    meta.lang = Some("no".into());
    meta.site_name = Some("null".into());
    meta.image = Some("&img *star !bang".into());
    meta.keywords = TRICKY.iter().map(|s| s.to_string()).collect();
    meta
}

#[test]
fn every_value_round_trips() {
    for &value in TRICKY {
        let mut meta = Metadata::default();
        meta.title = Some(value.to_string());
        meta.keywords = vec![value.to_string()];
        let doc = meta.to_markdown_document("Body.");
        let map = read(&doc);
        assert_eq!(map["title"], Value::Str(value.to_string()), "{doc}");
        assert_eq!(
            map["keywords"],
            Value::List(vec![value.to_string()]),
            "{doc}"
        );
        assert_eq!(map["word_count"], Value::Int(1), "{doc}");
    }
}

#[test]
fn a_yaml_parser_reads_back_every_value() {
    let meta = tricky_metadata();
    let doc = meta.to_markdown_document("# Heading\n\nSome *text*.");
    let Some(json) = ruby_yaml(&doc) else {
        eprintln!("ruby not found: skipping the YAML parser check");
        return;
    };
    let expected = serde_json::json!({
        "title": meta.title,
        "canonical": meta.canonical,
        "author": meta.author,
        "published": meta.published,
        "description": meta.description,
        "lang": meta.lang,
        "site_name": meta.site_name,
        "image": meta.image,
        "keywords": meta.keywords,
        "word_count": 3,
    });
    // Value by value first, so a failure names the value.
    for (i, &value) in TRICKY.iter().enumerate() {
        assert_eq!(json["keywords"][i], value, "{value:?}");
    }
    assert_eq!(json, expected, "{doc}");
}

#[test]
fn fields_in_order_missing_and_empty_ones_left_out() {
    let mut meta = Metadata::default();
    meta.image = Some("https://example.com/i.png".into());
    meta.title = Some("T".into());
    meta.author = Some(String::new());
    meta.keywords = vec![String::new()];
    assert_eq!(
        meta.to_markdown_document("one two"),
        "---\ntitle: \"T\"\nimage: \"https://example.com/i.png\"\nword_count: 2\n---\n\none two"
    );
    // No Markdown: the frontmatter alone.
    assert_eq!(
        Metadata::default().to_markdown_document("\n"),
        "---\nword_count: 0\n---"
    );
    let doc = tricky_metadata().to_markdown_document("");
    let full = read(&doc);
    let keys: Vec<&str> = frontmatter(&doc)
        .lines()
        .filter(|l| !l.starts_with(' '))
        .filter_map(|l| l.split(':').next())
        .collect();
    assert_eq!(
        keys,
        [
            "title",
            "canonical",
            "author",
            "published",
            "description",
            "lang",
            "site_name",
            "image",
            "keywords",
            "word_count"
        ]
    );
    assert_eq!(full.len(), keys.len());
}

#[test]
fn from_a_page() {
    let html = r#"<!doctype html><html lang="en-GB"><head>
        <title>Arena trees: why?</title>
        <meta name="description" content="Nodes in one vector.">
        <meta name="author" content="Ada Lovelace">
        <meta property="article:published_time" content="2026-11-30">
        <meta property="og:site_name" content="The Blog">
        <meta property="og:image" content="/cover.png">
        <meta name="keywords" content="rust, trees">
        <link rel="canonical" href="/posts/arena">
        </head><body><nav><a href="/">Home</a></nav>
        <article><h2>Arena trees</h2><p>Store every <a href="/node">node</a> in one vector.</p></article>
        </body></html>"#;
    let dom = parse(html);
    let doc = dom.to_markdown_document();
    assert_eq!(
        doc,
        "---\n\
         title: \"Arena trees: why?\"\n\
         canonical: \"/posts/arena\"\n\
         author: \"Ada Lovelace\"\n\
         published: \"2026-11-30\"\n\
         description: \"Nodes in one vector.\"\n\
         lang: \"en-GB\"\n\
         site_name: \"The Blog\"\n\
         image: \"/cover.png\"\n\
         keywords:\n  - \"rust\"\n  - \"trees\"\n\
         word_count: 9\n\
         ---\n\n\
         [Home](/)\n\n## Arena trees\n\nStore every [node](/node) in one vector."
    );

    // With a base URL, the frontmatter's URLs are resolved like the links.
    let opts = MarkdownOptions::new().base_url("https://blog.example/posts/x");
    let doc = dom.to_markdown_document_with(&opts);
    assert!(
        doc.contains("canonical: \"https://blog.example/posts/arena\"\n"),
        "{doc}"
    );
    assert!(
        doc.contains("image: \"https://blog.example/cover.png\"\n"),
        "{doc}"
    );
    assert!(
        doc.ends_with("[node](https://blog.example/node) in one vector."),
        "{doc}"
    );

    // A node gets the whole page's metadata, and its own word count.
    let article = dom.find_by_tag("article").next().unwrap();
    let doc = article.to_markdown_document();
    assert!(
        doc.starts_with("---\ntitle: \"Arena trees: why?\"\n"),
        "{doc}"
    );
    assert!(
        doc.contains("\nword_count: 8\n---\n\n## Arena trees\n\n"),
        "{doc}"
    );
    assert_eq!(
        doc,
        dom.metadata().to_markdown_document(&article.to_markdown())
    );
}

#[test]
fn an_empty_page_has_only_a_word_count() {
    assert_eq!(parse("").to_markdown_document(), "---\nword_count: 0\n---");
    assert_eq!(
        parse("<p>x</p>").to_markdown_document(),
        "---\nword_count: 1\n---\n\nx"
    );
}
