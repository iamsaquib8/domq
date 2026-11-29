//! Markdown documents with YAML frontmatter ([`Dom::to_markdown_document`]),
//! behind the `markdown` feature.
//!
//! The YAML is written by hand: every value is a double-quoted scalar with
//! backslash escapes, so no title, author or description can turn into
//! another YAML type (`yes`, `null`, `1.0`), a comment (`#`), a key (`a: b`),
//! an anchor or a tag, and the block parses the same in YAML 1.1 and 1.2.

use alloc::string::String;

use super::markdown::MarkdownOptions;
use crate::extract::Metadata;
use crate::tree::{Dom, NodeRef};

impl Metadata {
    /// `markdown` with these fields in front of it as YAML frontmatter: the
    /// document [`Dom::to_markdown_document`] writes, for metadata and
    /// Markdown taken separately (say, the metadata of the whole page and the
    /// Markdown of its main content).
    ///
    /// The frontmatter has a line for each field that is set and not empty,
    /// in this order: `title`, `canonical`, `author`, `published`,
    /// `description`, `lang`, `site_name`, `image`, then `keywords` as a
    /// list, then `word_count`, the number of words in `markdown`. Every
    /// value is a double-quoted YAML string with backslash escapes (`\"`,
    /// `\\`, `\n`, `\uXXXX` for control characters and line separators), so
    /// any YAML parser reads back exactly the text that was written. URLs are
    /// written as they are in the metadata (see [`Metadata`]).
    ///
    /// A word is a run of characters between whitespace that holds a letter
    /// or a digit, and each Chinese or Japanese character or Korean syllable
    /// counts as one, as word processors count them. Markdown punctuation
    /// (`#`, `-`, `>`, `|`, `**`) is not a word; list numbers and the URLs of
    /// reference definitions are.
    ///
    /// The frontmatter is followed by a blank line and `markdown`, or ends the
    /// output when `markdown` is empty. There is no trailing newline.
    ///
    /// ```
    /// let dom = domq::parse(r#"<html lang="en"><head>
    ///   <title>Notes: "fast" parsers</title>
    ///   <meta name="keywords" content="rust, html">
    /// </head><body><article><p>Arena trees, explained.</p></article></body></html>"#);
    /// let article = dom.find_by_tag("article").next().unwrap();
    /// let doc = dom.metadata().to_markdown_document(&article.to_markdown());
    /// assert_eq!(doc, r#"---
    /// title: "Notes: \"fast\" parsers"
    /// lang: "en"
    /// keywords:
    ///   - "rust"
    ///   - "html"
    /// word_count: 3
    /// ---
    ///
    /// Arena trees, explained."#);
    /// ```
    pub fn to_markdown_document(&self, markdown: &str) -> String {
        let markdown = markdown.trim_matches('\n');
        let mut out = String::with_capacity(markdown.len() + 256);
        out.push_str("---\n");
        let fields = [
            ("title", &self.title),
            ("canonical", &self.canonical),
            ("author", &self.author),
            ("published", &self.published),
            ("description", &self.description),
            ("lang", &self.lang),
            ("site_name", &self.site_name),
            ("image", &self.image),
        ];
        for (key, value) in fields {
            if let Some(value) = value.as_deref().filter(|v| !v.is_empty()) {
                out.push_str(key);
                out.push_str(": ");
                push_yaml_string(&mut out, value);
                out.push('\n');
            }
        }
        let mut keywords = self.keywords.iter().filter(|k| !k.is_empty()).peekable();
        if keywords.peek().is_some() {
            out.push_str("keywords:\n");
            for keyword in keywords {
                out.push_str("  - ");
                push_yaml_string(&mut out, keyword);
                out.push('\n');
            }
        }
        out.push_str("word_count: ");
        push_decimal(&mut out, word_count(markdown));
        out.push_str("\n---");
        if !markdown.is_empty() {
            out.push_str("\n\n");
            out.push_str(markdown);
        }
        out
    }
}

impl Dom {
    /// The document as Markdown ([`Dom::to_markdown`]) behind YAML
    /// frontmatter made from its [`Dom::metadata`]: title, canonical URL,
    /// author, publication date, description, language, site name, image,
    /// keywords and the word count. The format is described on
    /// [`Metadata::to_markdown_document`]; notes apps, static-site generators
    /// and RAG stores read it as is.
    ///
    /// ```
    /// let dom = domq::parse(r#"<html lang="en"><head>
    ///   <title>Shipping a parser</title>
    ///   <meta name="author" content="Ada">
    ///   <meta name="description" content="What we learned: #1 is 'test'.">
    ///   <link rel="canonical" href="https://example.com/p/1">
    /// </head><body><p>It went <em>well</em>.</p></body></html>"#);
    /// assert_eq!(dom.to_markdown_document(), r#"---
    /// title: "Shipping a parser"
    /// canonical: "https://example.com/p/1"
    /// author: "Ada"
    /// description: "What we learned: #1 is 'test'."
    /// lang: "en"
    /// word_count: 3
    /// ---
    ///
    /// It went *well*."#);
    /// ```
    pub fn to_markdown_document(&self) -> String {
        document(self, &self.to_markdown(), None)
    }

    /// [`Dom::to_markdown_document`] with custom options; see
    /// [`MarkdownOptions`]. With a [`base_url`](MarkdownOptions::base_url),
    /// the `canonical` and `image` URLs are resolved like the links below
    /// them.
    ///
    /// ```
    /// use domq::MarkdownOptions;
    ///
    /// let dom = domq::parse(r#"<head><title>Docs</title>
    ///   <meta property="og:image" content="/cover.png"></head>
    ///   <body><p><a href="intro">Intro</a></p></body>"#);
    /// let opts = MarkdownOptions::new().base_url("https://example.com/docs/");
    /// assert_eq!(dom.to_markdown_document_with(&opts), r#"---
    /// title: "Docs"
    /// image: "https://example.com/cover.png"
    /// word_count: 1
    /// ---
    ///
    /// [Intro](https://example.com/docs/intro)"#);
    /// ```
    pub fn to_markdown_document_with(&self, options: &MarkdownOptions) -> String {
        document(
            self,
            &self.to_markdown_with(options),
            options.base_url.as_deref(),
        )
    }
}

impl NodeRef<'_> {
    /// This node's subtree as Markdown behind YAML frontmatter made from the
    /// metadata of the **whole page** it belongs to; see
    /// [`Dom::to_markdown_document`]. The word count is the subtree's.
    ///
    /// ```
    /// let dom = domq::parse(
    ///     "<head><title>Arena trees</title></head>\
    ///      <body><nav>Home</nav><article><p>One vector, many nodes.</p></article></body>",
    /// );
    /// let article = dom.find_by_tag("article").next().unwrap();
    /// assert_eq!(
    ///     article.to_markdown_document(),
    ///     "---\ntitle: \"Arena trees\"\nword_count: 4\n---\n\nOne vector, many nodes.",
    /// );
    /// ```
    pub fn to_markdown_document(&self) -> String {
        document(self.dom(), &self.to_markdown(), None)
    }

    /// [`NodeRef::to_markdown_document`] with custom options; see
    /// [`Dom::to_markdown_document_with`].
    ///
    /// ```
    /// use domq::{ImageStyle, MarkdownOptions};
    ///
    /// let dom = domq::parse(
    ///     "<head><title>Gallery</title></head><main><img src='a.png' alt='A cat'></main>",
    /// );
    /// let main = dom.find_by_tag("main").next().unwrap();
    /// let opts = MarkdownOptions::new().image_style(ImageStyle::AltOnly);
    /// assert_eq!(
    ///     main.to_markdown_document_with(&opts),
    ///     "---\ntitle: \"Gallery\"\nword_count: 2\n---\n\nA cat",
    /// );
    /// ```
    pub fn to_markdown_document_with(&self, options: &MarkdownOptions) -> String {
        let base = options.base_url.as_deref();
        document(self.dom(), &self.to_markdown_with(options), base)
    }
}

/// `markdown` behind the frontmatter of `dom`'s metadata, its URLs resolved
/// against the base the Markdown's links use (from the
/// [`base_url`](MarkdownOptions::base_url) option, `page`).
fn document(dom: &Dom, markdown: &str, page: Option<&str>) -> String {
    let mut meta = dom.metadata();
    if let Some(base) = page.and_then(|b| dom.base_url(Some(b))) {
        for url in [&mut meta.canonical, &mut meta.image].into_iter().flatten() {
            *url = crate::url::resolve_url(&base, url);
        }
    }
    meta.to_markdown_document(markdown)
}

/// Append `s` as a double-quoted YAML scalar. Escaped: `"` and `\`; line
/// breaks and tabs; and every character YAML does not allow as is (C0 and C1
/// controls, DEL, the byte-order mark, U+FFFE and U+FFFF) or reads as a line
/// break in YAML 1.1 (NEL is a C1 control; U+2028, U+2029).
fn push_yaml_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\x1f'
            | '\x7f'..='\u{9f}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{feff}'
            | '\u{fffe}'
            | '\u{ffff}' => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push_str("\\u");
                let code = u32::from(c);
                for shift in [12, 8, 4, 0] {
                    let digit = HEX.get(((code >> shift) & 0xF) as usize).copied();
                    out.push(char::from(digit.unwrap_or(b'0')));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_decimal(out: &mut String, n: usize) {
    use core::fmt::Write as _;
    let _ = write!(out, "{n}");
}

/// The number of words in `text`: runs between whitespace that hold a letter
/// or a digit, where each CJK character counts as a word of its own (see
/// [`Metadata::to_markdown_document`]).
fn word_count(text: &str) -> usize {
    text.split(char::is_whitespace)
        .map(|run| {
            let cjk = run.chars().filter(|&c| is_cjk(c)).count();
            let other = run.chars().any(|c| c.is_alphanumeric() && !is_cjk(c));
            cjk + usize::from(other)
        })
        .sum()
}

/// Chinese, Japanese and Korean characters, which are written without spaces
/// between words: CJK ideographs, kana and Hangul syllables.
fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30ff}'     // Hiragana, Katakana
        | '\u{3400}'..='\u{4dbf}'   // CJK Extension A
        | '\u{4e00}'..='\u{9fff}'   // CJK Unified Ideographs
        | '\u{ac00}'..='\u{d7af}'   // Hangul syllables
        | '\u{f900}'..='\u{faff}'   // CJK Compatibility Ideographs
        | '\u{20000}'..='\u{3134f}' // CJK Extensions B–H
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(s: &str) -> String {
        let mut out = String::new();
        push_yaml_string(&mut out, s);
        out
    }

    #[test]
    fn yaml_strings_are_escaped() {
        assert_eq!(yaml(""), r#""""#);
        assert_eq!(yaml(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert_eq!(yaml("x\ny\r\tz"), r#""x\ny\r\tz""#);
        assert_eq!(yaml("\0\x1b\x7f\u{85}"), r#""\u0000\u001B\u007F\u0085""#);
        assert_eq!(yaml("\u{2028}\u{2029}\u{feff}"), r#""\u2028\u2029\uFEFF""#);
        assert_eq!(yaml("é 日本 🦀 # : - ?"), "\"é 日本 🦀 # : - ?\"");
    }

    #[test]
    fn words_are_counted() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("# Title\n\n- one\n- two"), 3);
        assert_eq!(word_count("[a link](https://example.com) | --- | **b**"), 3);
        assert_eq!(word_count("日本語のテキスト"), 8);
        assert_eq!(word_count("Rust语言 is 好"), 5);
        assert_eq!(word_count("한국어 문장"), 5);
        assert_eq!(word_count("a\u{a0}b\u{3000}c"), 3);
    }
}
