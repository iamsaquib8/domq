//! The one list of URL-bearing attributes, which [`Dom::links`],
//! [`Dom::resources`] and the URL pass all read, and the pass itself:
//! [`Dom::rewrite_urls`], [`Dom::absolutize_urls`] and
//! [`Dom::strip_tracking_params`].

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::node::NodeId;
use crate::tree::{Dom, NodeRef};
use crate::url::{is_ascii_space, resolve_url, srcset_candidates, strip_tracking};

/// How an attribute's value holds its URLs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The whole value is one URL.
    One,
    /// `srcset` candidates: a URL and a descriptor each, comma-separated.
    Srcset,
    /// URLs separated by ASCII whitespace (`ping`).
    List,
    /// Inline CSS, with a URL in each `url(…)` (`style`).
    Css,
    /// The `content` of a `<meta http-equiv=refresh>`: `5; url=…`.
    Refresh,
}

/// Which extraction reports an attribute's URLs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Report {
    /// [`Dom::links`]: hyperlinks.
    Links,
    /// [`Dom::resources`]: what the page loads.
    Resources,
    /// Neither: only the URL pass rewrites these.
    Neither,
}

/// The elements an attribute holds URLs on.
#[derive(Clone, Copy, Debug)]
enum On {
    Any,
    Only(&'static [&'static str]),
    /// Every element but these, which have their own entry.
    AllBut(&'static [&'static str]),
}

/// One URL-bearing attribute.
#[derive(Debug)]
pub(crate) struct UrlAttr {
    pub(crate) name: &'static str,
    on: On,
    pub(crate) kind: Kind,
    pub(crate) report: Report,
}

impl UrlAttr {
    /// Whether this attribute holds URLs on a `tag` element.
    pub(crate) fn applies_to(&self, tag: &str) -> bool {
        match self.on {
            On::Any => true,
            On::Only(tags) => tags.contains(&tag),
            On::AllBut(tags) => !tags.contains(&tag),
        }
    }
}

const fn url(name: &'static str, on: On, kind: Kind, report: Report) -> UrlAttr {
    UrlAttr {
        name,
        on,
        kind,
        report,
    }
}

/// The URL-bearing attributes that [`Dom::links`] and [`Dom::resources`]
/// report, the resources in the order they come for one element. With
/// [`OTHER_URL_ATTRS`], every URL-bearing attribute: two slices rather than
/// one, so that the extraction code (and the wasm module, which has it but
/// not the pass) carries only the entries it reads.
pub(crate) const REPORTED_URL_ATTRS: &[UrlAttr] = &[
    url("href", On::Only(&["a", "area"]), Kind::One, Report::Links),
    url("href", On::Only(&["link"]), Kind::One, Report::Resources),
    url("src", On::Any, Kind::One, Report::Resources),
    url("srcset", On::Any, Kind::Srcset, Report::Resources),
    url("poster", On::Any, Kind::One, Report::Resources),
    url("data", On::Only(&["object"]), Kind::One, Report::Resources),
];

/// The URL-bearing attributes that only the URL pass rewrites (see
/// [`REPORTED_URL_ATTRS`]). Some of them do load something into the page
/// (`imagesrcset`, `background`, SVG `<image href>`, `data-src`, CSS
/// `url()`s), but [`Dom::resources`] has never reported them.
pub(crate) const OTHER_URL_ATTRS: &[UrlAttr] = &[
    // `<base>`, SVG's `<image>`, `<use>`, …: `href` anywhere else.
    url(
        "href",
        On::AllBut(&["a", "area", "link"]),
        Kind::One,
        Report::Neither,
    ),
    url(
        "xlink:href",
        On::Only(&["a", "image", "use"]),
        Kind::One,
        Report::Neither,
    ),
    url(
        "imagesrcset",
        On::Only(&["link"]),
        Kind::Srcset,
        Report::Neither,
    ),
    url("action", On::Any, Kind::One, Report::Neither),
    url("formaction", On::Any, Kind::One, Report::Neither),
    url("cite", On::Any, Kind::One, Report::Neither),
    url(
        "ping",
        On::Only(&["a", "area"]),
        Kind::List,
        Report::Neither,
    ),
    // The elements the HTML standard's rendering section reads it on.
    url(
        "background",
        On::Only(&["body", "table", "thead", "tbody", "tfoot", "tr", "td", "th"]),
        Kind::One,
        Report::Neither,
    ),
    url("data-src", On::Any, Kind::One, Report::Neither),
    url("style", On::Any, Kind::Css, Report::Neither),
    url(
        "content",
        On::Only(&["meta"]),
        Kind::Refresh,
        Report::Neither,
    ),
];

/// Every URL-bearing attribute of a `tag` element. No name comes twice for
/// one element.
fn url_attrs(tag: &str) -> impl Iterator<Item = &'static UrlAttr> + '_ {
    REPORTED_URL_ATTRS
        .iter()
        .chain(OTHER_URL_ATTRS)
        .filter(move |attr| attr.applies_to(tag))
}

/// The attribute holding a `tag` element's hyperlink, if it can have one.
pub(crate) fn link_attr(tag: &str) -> Option<&'static str> {
    REPORTED_URL_ATTRS
        .iter()
        .find(|attr| attr.report == Report::Links && attr.applies_to(tag))
        .map(|attr| attr.name)
}

/// The attributes holding a `tag` element's resources, in order.
pub(crate) fn resource_attrs(tag: &str) -> impl Iterator<Item = &'static UrlAttr> + '_ {
    REPORTED_URL_ATTRS
        .iter()
        .filter(move |attr| attr.report == Report::Resources && attr.applies_to(tag))
}

impl Dom {
    /// Rewrite every URL in the document, in place: `rewrite` gets each URL
    /// as written and returns its replacement, or `None` to leave it as it
    /// is. Returns how many attribute values changed.
    ///
    /// The URLs are those [`Dom::links`] and [`Dom::resources`] report, and
    /// every other URL-bearing attribute; the one list of them is:
    ///
    /// - `href` on any element (`<a>`, `<link>`, `<base>`, SVG `<image>`
    ///   and `<use>`, …), and `xlink:href` on `<a>`, `<image>` and `<use>`;
    /// - `src`, `poster`, `cite`, `action`, `formaction` and `data-src` on
    ///   any element, `data` on `<object>`, and `background` on `<body>`
    ///   and table elements;
    /// - each candidate of a `srcset`, and of an `imagesrcset` on `<link>`;
    /// - each URL of a `ping` (on `<a>` and `<area>`), a space-separated
    ///   list;
    /// - each `url(…)` in a `style` attribute;
    /// - the URL in the `content` of a `<meta http-equiv="refresh">`
    ///   (`5; url=/next`).
    ///
    /// When `rewrite` replaces one URL of a `srcset` or a `ping`, the whole
    /// value is written out again, its candidates joined with `", "` (as
    /// [`resolve_srcset`](crate::resolve_srcset) does) or its URLs with a
    /// space. In `style` and `content` only the URL's own text changes (a
    /// URL in CSS is quoted if it must be). With a repeated attribute
    /// (`<a href=a href=b>`), the first one is read and rewritten, as with
    /// [`NodeRef::attr`]. Removed nodes are left alone.
    ///
    /// [`Dom::absolutize_urls`] and [`Dom::strip_tracking_params`] are two
    /// common rewrites.
    ///
    /// ```
    /// let mut dom = domq::parse(
    ///     r#"<a href="/docs/">Docs</a> <img src="/img/a.png" srcset="/img/a.png 1x, /img/b.png 2x">"#,
    /// );
    /// // Point the images at a CDN; leave the links alone.
    /// let changed = dom.rewrite_urls(|url| {
    ///     url.strip_prefix("/img/").map(|rest| format!("https://cdn.example.com/{rest}"))
    /// });
    /// assert_eq!(changed, 2);
    /// assert_eq!(
    ///     dom.to_html(),
    ///     r#"<a href="/docs/">Docs</a> <img src="https://cdn.example.com/a.png" srcset="https://cdn.example.com/a.png 1x, https://cdn.example.com/b.png 2x">"#,
    /// );
    /// ```
    pub fn rewrite_urls(&mut self, mut rewrite: impl FnMut(&str) -> Option<String>) -> usize {
        self.rewrite_url_attrs(&mut |_, url| rewrite(url))
    }

    /// Make every URL in the document absolute, in place, by resolving it
    /// against [`Dom::base_url`]`(base)` with [`resolve_url`]: what a
    /// browser does with them, so the page means the same wherever it is
    /// saved or sent. Returns how many attribute values changed.
    ///
    /// `base` is the URL the page came from. The page's `<base href>` is
    /// honoured, as in [`Dom::links`], and is itself resolved against
    /// `base` (or left as written when `base` is `None`). With neither a
    /// `base` nor a `<base href>` nothing changes. The URLs are those
    /// [`Dom::rewrite_urls`] lists; `javascript:`, `data:` and other opaque
    /// URLs are kept as written, apart from the clean-up [`resolve_url`]
    /// does. To resolve every URL against one base and ignore `<base
    /// href>`, rewrite them with [`resolve_url`] in [`Dom::rewrite_urls`].
    ///
    /// ```
    /// let mut dom = domq::parse(
    ///     r#"<head><base href="/blog/"></head>
    ///        <a href="post.html" ping="/track">Post</a>
    ///        <img srcset="a.png 1x, a@2x.png 2x">
    ///        <div style="background: url('bg.png')"></div>"#,
    /// );
    /// dom.absolutize_urls(Some("https://example.com/index.html"));
    /// let attr = |tag, name| dom.find_by_tag(tag).next().and_then(|n| n.attr(name));
    /// assert_eq!(attr("base", "href"), Some("https://example.com/blog/"));
    /// assert_eq!(attr("a", "href"), Some("https://example.com/blog/post.html"));
    /// assert_eq!(attr("a", "ping"), Some("https://example.com/track"));
    /// assert_eq!(
    ///     attr("img", "srcset"),
    ///     Some("https://example.com/blog/a.png 1x, https://example.com/blog/a@2x.png 2x"),
    /// );
    /// assert_eq!(attr("div", "style"), Some("background: url('https://example.com/blog/bg.png')"));
    /// ```
    pub fn absolutize_urls(&mut self, base: Option<&str>) -> usize {
        let Some(resolved) = self.base_url(base) else {
            return 0;
        };
        self.rewrite_url_attrs(&mut |on_base, url| {
            // `<base href>` is relative to the page, not to itself.
            let against = if on_base { base? } else { resolved.as_str() };
            Some(resolve_url(against, url))
        })
    }

    /// Remove tracking parameters from every URL in the document, in place:
    /// `utm_*` campaign tags and the click IDs of Google, Meta and Microsoft
    /// ads (`gclid`, `dclid`, `gbraid`, `wbraid`, `fbclid`, `msclkid`), with
    /// names matched ASCII case-insensitively. It is the list the Markdown
    /// LLM preset (`MarkdownOptions::llm`) strips. Other parameters and the
    /// fragment are kept; the `?` goes when nothing is left after it.
    /// Returns how many attribute values changed.
    ///
    /// The URLs are those [`Dom::rewrite_urls`] lists.
    ///
    /// ```
    /// let mut dom = domq::parse(
    ///     r#"<a href="/x?id=7&amp;utm_source=mail&amp;fbclid=abc#top">x</a> <a href="/y?utm_medium=a">y</a>"#,
    /// );
    /// assert_eq!(dom.strip_tracking_params(), 2);
    /// assert_eq!(dom.to_html(), r#"<a href="/x?id=7#top">x</a> <a href="/y">y</a>"#);
    /// ```
    pub fn strip_tracking_params(&mut self) -> usize {
        self.rewrite_url_attrs(&mut |_, url| strip_tracking(url))
    }

    /// The URL pass: `rewrite` gets whether the element is a `<base>` and
    /// a URL. The edits are made after the walk, which only reads.
    fn rewrite_url_attrs(
        &mut self,
        rewrite: &mut dyn FnMut(bool, &str) -> Option<String>,
    ) -> usize {
        let mut edits: Vec<(NodeId, &'static str, String)> = Vec::new();
        for node in self.nodes() {
            let Some(tag) = node.tag_name() else {
                continue;
            };
            let on_base = tag == "base";
            for attr in url_attrs(tag) {
                let Some(value) = node.attr(attr.name) else {
                    continue;
                };
                if attr.kind == Kind::Refresh && !is_refresh(node) {
                    continue;
                }
                let new = rewrite_value(attr.kind, value, &mut |url| rewrite(on_base, url));
                if let Some(new) = new.filter(|new| new != value) {
                    edits.push((node.id(), attr.name, new));
                }
            }
        }
        let changed = edits.len();
        for (id, name, value) in edits {
            self.set_attr(id, name, &value);
        }
        changed
    }
}

/// Whether `node` is a `<meta http-equiv=refresh>`.
fn is_refresh(node: NodeRef<'_>) -> bool {
    node.attr("http-equiv")
        .is_some_and(|v| v.eq_ignore_ascii_case("refresh"))
}

/// `value` (of an attribute holding URLs as `kind` says) with its URLs
/// rewritten by `rewrite`, or `None` if `rewrite` replaced none.
fn rewrite_value(
    kind: Kind,
    value: &str,
    rewrite: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<String> {
    match kind {
        Kind::One => rewrite(value),
        Kind::Srcset => {
            let (mut out, mut replaced) = (String::with_capacity(value.len()), false);
            for (url, descriptor) in srcset_candidates(value) {
                if !out.is_empty() {
                    out.push_str(", ");
                }
                push_rewritten(&mut out, url, rewrite, &mut replaced);
                if !descriptor.is_empty() {
                    out.push(' ');
                    out.push_str(descriptor);
                }
            }
            replaced.then_some(out)
        }
        Kind::List => {
            let (mut out, mut replaced) = (String::with_capacity(value.len()), false);
            for url in value.split(is_ascii_space).filter(|url| !url.is_empty()) {
                if !out.is_empty() {
                    out.push(' ');
                }
                push_rewritten(&mut out, url, rewrite, &mut replaced);
            }
            replaced.then_some(out)
        }
        Kind::Css => rewrite_css_urls(value, rewrite),
        Kind::Refresh => {
            let (start, end) = refresh_url(value)?;
            let url = value.get(start..end)?;
            let new = rewrite(url)?;
            let mut out = String::with_capacity(value.len() + new.len());
            out.push_str(value.get(..start)?);
            out.push_str(&new);
            out.push_str(value.get(end..)?);
            Some(out)
        }
    }
}

/// Push `url`, or what `rewrite` replaces it with (noting that in
/// `replaced`).
fn push_rewritten(
    out: &mut String,
    url: &str,
    rewrite: &mut dyn FnMut(&str) -> Option<String>,
    replaced: &mut bool,
) {
    match rewrite(url) {
        Some(new) => {
            out.push_str(&new);
            *replaced = true;
        }
        None => out.push_str(url),
    }
}

/// Whether `b` can be part of a CSS identifier (so `url(` after it is the
/// end of another function's name, as in `myurl(`).
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'\\') || b >= 0x80
}

/// Whether `b` is CSS whitespace.
fn is_css_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C')
}

/// The position of the next byte of `bytes` from `at` that is not CSS
/// whitespace.
fn skip_css_space(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(|&b| is_css_space(b)) {
        at += 1;
    }
    at
}

/// The CSS string whose opening quote is at `at`: `Ok` with the position
/// of its closing quote, or `Err` with where it stops without one (a line
/// break, which makes it a bad string, or the end).
fn css_string_end(bytes: &[u8], at: usize) -> Result<usize, usize> {
    let quote = bytes.get(at).copied();
    let mut i = at + 1;
    loop {
        match bytes.get(i) {
            None => return Err(bytes.len()),
            Some(b'\\') => i += 2,
            Some(b'\n' | b'\r' | b'\x0C') => return Err(i),
            Some(&b) if Some(b) == quote => return Ok(i),
            Some(_) => i += 1,
        }
    }
}

/// The byte offset of the next `url(` (ASCII case-insensitive) in `css`,
/// from `from`, that is a function: not the end of a longer name
/// (`myurl(`), nor inside a string or a comment.
fn find_url_function(css: &str, from: usize) -> Option<usize> {
    let bytes = css.as_bytes();
    let mut at = from;
    while let Some(&b) = bytes.get(at) {
        match b {
            b'"' | b'\'' => {
                at = match css_string_end(bytes, at) {
                    Ok(close) => close + 1,
                    Err(stop) => stop,
                };
            }
            b'\\' => at += 2,
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at = bytes
                    .get(at + 2..)
                    .and_then(|rest| rest.windows(2).position(|w| w == b"*/"))
                    .map_or(bytes.len(), |end| at + 2 + end + 2);
            }
            b'u' | b'U'
                if bytes
                    .get(at..at + 4)
                    .is_some_and(|w| w.eq_ignore_ascii_case(b"url("))
                    && !at
                        .checked_sub(1)
                        .and_then(|before| bytes.get(before))
                        .is_some_and(|&b| is_ident_byte(b)) =>
            {
                return Some(at);
            }
            _ => at += 1,
        }
    }
    None
}

/// Where the CSS escape whose `\\` is at `at` ends: after up to six hex
/// digits and one whitespace, or after the one character escaped.
fn after_escape(bytes: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    if !bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
        return i + 1;
    }
    while i < at + 7 && bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
        i += 1;
    }
    if bytes.get(i).is_some_and(|&b| is_css_space(b)) {
        i += 1;
    }
    i
}

/// A `url(…)` found in CSS: where its URL is, the quote around it (if
/// any), and where the `url(…)` ends (after its `)`).
struct CssUrl {
    start: usize,
    end: usize,
    quote: Option<u8>,
    close: usize,
}

/// The `url(…)` whose `(` ends just before `open`, if it is well formed: a
/// quoted string or an unquoted URL, in optional whitespace, then `)`.
/// Otherwise `Err` with where to go on looking for the next one.
fn css_url(css: &str, open: usize) -> Result<CssUrl, usize> {
    let bytes = css.as_bytes();
    let start = skip_css_space(bytes, open);
    let quote = bytes
        .get(start)
        .copied()
        .filter(|&b| b == b'"' || b == b'\'');
    let (start, end, after) = match quote {
        Some(_) => {
            let close = css_string_end(bytes, start)?;
            (start + 1, close, close + 1)
        }
        None => {
            let mut at = start;
            while let Some(&b) = bytes.get(at) {
                match b {
                    b'\\' => at = after_escape(bytes, at),
                    b')' => break,
                    b if is_css_space(b) => break,
                    // A bad URL.
                    b'"' | b'\'' | b'(' => return Err(at),
                    _ => at += 1,
                }
            }
            let at = at.min(bytes.len());
            (start, at, at)
        }
    };
    let close = skip_css_space(bytes, after);
    if bytes.get(close) != Some(&b')') || end <= start {
        return Err(close.max(open));
    }
    Ok(CssUrl {
        start,
        end,
        quote,
        close: close + 1,
    })
}

/// `css` with the URL of every `url(…)` rewritten by `rewrite`, or `None`
/// if it replaced none. CSS escapes are undone before `rewrite` sees a URL
/// and written again after. Strings and other functions
/// (`image-set("a.png" 1x)`) are not read.
fn rewrite_css_urls(css: &str, rewrite: &mut dyn FnMut(&str) -> Option<String>) -> Option<String> {
    let mut out = String::new();
    // How much of `css` is in `out`, and where to look for the next `url(`.
    let (mut copied, mut from) = (0, 0);
    while let Some(at) = find_url_function(css, from) {
        let found = match css_url(css, at + 4) {
            Ok(found) => found,
            Err(resume) => {
                from = resume.max(at + 4);
                continue;
            }
        };
        from = found.close;
        let Some(url) = css.get(found.start..found.end) else {
            continue;
        };
        let Some(new) = rewrite(&css_unescape(url)) else {
            continue;
        };
        out.push_str(css.get(copied..found.start)?);
        push_css_url(&mut out, &new, found.quote);
        copied = found.end;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(css.get(copied..)?);
    Some(out)
}

/// `text` (the inside of a CSS string or unquoted URL) with its escapes
/// undone: `\` and up to six hex digits (and one whitespace after them) is
/// that character, `\` and a line break is nothing, `\` and another
/// character is that character.
fn css_unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(&next) = chars.peek() else {
            break;
        };
        if next.is_ascii_hexdigit() {
            let mut code = 0u32;
            for _ in 0..6 {
                let Some(digit) = chars.peek().and_then(|c| c.to_digit(16)) else {
                    break;
                };
                code = code * 16 + digit;
                chars.next();
            }
            if chars.peek().is_some_and(char::is_ascii_whitespace) {
                chars.next();
            }
            out.push(
                char::from_u32(code)
                    .filter(|&c| c != '\0')
                    .unwrap_or('\u{FFFD}'),
            );
        } else {
            chars.next();
            if !matches!(next, '\n' | '\r' | '\x0C') {
                out.push(next);
            }
        }
    }
    Cow::Owned(out)
}

/// Push `url` as the inside of a `url(…)` written with `quote` (or none):
/// escaped as a CSS string needs, or quoted if unquoted it would not read
/// back.
fn push_css_url(out: &mut String, url: &str, quote: Option<u8>) {
    let unsafe_unquoted = |c: char| {
        c.is_ascii_whitespace()
            || c.is_ascii_control()
            || matches!(c, '"' | '\'' | '(' | ')' | '\\')
    };
    match quote {
        Some(q) => push_css_string(out, url, char::from(q)),
        None if !url.contains(unsafe_unquoted) => out.push_str(url),
        None => {
            out.push('"');
            push_css_string(out, url, '"');
            out.push('"');
        }
    }
}

/// Push `text` as the inside of a CSS string quoted with `quote`.
fn push_css_string(out: &mut String, text: &str, quote: char) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\a "),
            '\r' => out.push_str("\\d "),
            '\x0C' => out.push_str("\\c "),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
}

/// Where the URL is in the `content` of a `<meta http-equiv=refresh>`
/// (`5; url=/next`, `0;URL='/x'`, `3, /next`), read as the HTML standard's
/// shared declarative refresh steps do: a time, `;` or `,`, then an optional
/// `url=` and quote. `None` when there is no URL (`"5"`).
fn refresh_url(content: &str) -> Option<(usize, usize)> {
    let bytes = content.as_bytes();
    let space = |at: usize| {
        let mut at = at;
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let mut at = space(0);
    let time = at;
    while bytes
        .get(at)
        .is_some_and(|&b| b.is_ascii_digit() || b == b'.')
    {
        at += 1;
    }
    if at == time {
        return None;
    }
    match bytes.get(at) {
        None => return None,
        Some(b';' | b',') => {}
        Some(b) if b.is_ascii_whitespace() => {}
        Some(_) => return None,
    }
    at = space(at);
    if matches!(bytes.get(at), Some(b';' | b',')) {
        at += 1;
    }
    at = space(at);
    // `url =` (any case), if it is there.
    if bytes
        .get(at..at + 3)
        .is_some_and(|w| w.eq_ignore_ascii_case(b"url"))
    {
        let eq = space(at + 3);
        if bytes.get(eq) == Some(&b'=') {
            at = space(eq + 1);
        }
    }
    let quote = bytes.get(at).copied().filter(|&b| b == b'"' || b == b'\'');
    if quote.is_some() {
        at += 1;
    }
    let rest = content.get(at..)?;
    let len = match quote {
        Some(q) => rest.bytes().position(|b| b == q).unwrap_or(rest.len()),
        None => rest.len(),
    };
    let url = rest
        .get(..len)?
        .trim_end_matches(|c: char| c.is_ascii_whitespace());
    (!url.is_empty()).then_some((at, at + url.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn all() -> impl Iterator<Item = &'static UrlAttr> {
        REPORTED_URL_ATTRS.iter().chain(OTHER_URL_ATTRS)
    }

    #[test]
    fn no_attribute_is_listed_twice_for_an_element() {
        let mut tags: Vec<&str> = alloc::vec!["div", "svg", "p", "video", "iframe", "form"];
        for attr in all() {
            if let On::Only(list) | On::AllBut(list) = attr.on {
                tags.extend(list);
            }
        }
        for tag in tags {
            let names: Vec<&str> = url_attrs(tag).map(|a| a.name).collect();
            for (i, name) in names.iter().enumerate() {
                assert!(!names[..i].contains(name), "{tag}: {name} twice");
            }
        }
        // Resources come in the order `Dom::resources` documents.
        let order: Vec<&str> = REPORTED_URL_ATTRS
            .iter()
            .filter(|a| a.report == Report::Resources)
            .map(|a| a.name)
            .collect();
        assert_eq!(order, ["href", "src", "srcset", "poster", "data"]);
        assert!(OTHER_URL_ATTRS.iter().all(|a| a.report == Report::Neither));
    }

    #[test]
    fn links_and_resources_read_the_list() {
        assert_eq!(link_attr("a"), Some("href"));
        assert_eq!(link_attr("area"), Some("href"));
        assert_eq!(link_attr("link"), None);
        let names = |tag| resource_attrs(tag).map(|a| a.name).collect::<Vec<_>>();
        assert_eq!(names("link"), ["href", "src", "srcset", "poster"]);
        assert_eq!(names("object"), ["src", "srcset", "poster", "data"]);
        assert_eq!(names("a"), ["src", "srcset", "poster"]);
    }

    fn rewritten(kind: Kind, value: &str) -> Option<String> {
        rewrite_value(kind, value, &mut |url| {
            Some(resolve_url("https://e.com/d/", url))
        })
    }

    #[test]
    fn values_of_each_kind() {
        assert_eq!(
            rewritten(Kind::One, "a").as_deref(),
            Some("https://e.com/d/a")
        );
        assert_eq!(
            rewritten(Kind::Srcset, "a.png 1x,b.png 2x").as_deref(),
            Some("https://e.com/d/a.png 1x, https://e.com/d/b.png 2x")
        );
        assert_eq!(rewritten(Kind::Srcset, " , "), None);
        assert_eq!(
            rewritten(Kind::List, " /p1 \n p2 ").as_deref(),
            Some("https://e.com/p1 https://e.com/d/p2")
        );
        assert_eq!(rewritten(Kind::List, "  "), None);
        // A rewrite that replaces nothing leaves the value alone.
        let none = |kind, value| rewrite_value(kind, value, &mut |_| None);
        assert_eq!(none(Kind::Srcset, "a 1x"), None);
        assert_eq!(none(Kind::Css, "background:url(a)"), None);
        assert_eq!(none(Kind::Refresh, "0; url=/a"), None);
    }

    #[test]
    fn css_urls() {
        for (css, expected) in [
            (
                "background:url(a.png)",
                Some("background:url(https://e.com/d/a.png)"),
            ),
            (
                "background: URL( \"a b.png\" ) no-repeat; mask: url('/m.svg')",
                Some(
                    "background: URL( \"https://e.com/d/a%20b.png\" ) no-repeat; mask: url('https://e.com/m.svg')",
                ),
            ),
            // Escapes are undone, and a quote put back escaped.
            (r#"a:url("x\"y")"#, Some(r#"a:url("https://e.com/d/x\"y")"#)),
            (r"a:url(\61 .png)", Some("a:url(https://e.com/d/a.png)")),
            // Not `url(` functions, or not well formed: left alone.
            ("background:myurl(a.png)", None),
            ("content:'url(a.png)'", None),
            ("/* url(a.png) */ color: red", None),
            ("content:'url(a.png)x", None),
            ("background:url(a b)", None),
            ("background:url()", None),
            ("background:url(\"a.png\"", None),
            ("background:url(", None),
            ("image-set(\"a.png\" 1x)", None),
            ("color: red", None),
        ] {
            assert_eq!(rewritten(Kind::Css, css).as_deref(), expected, "{css}");
        }
        // An unquoted URL that would not read back is quoted.
        let quoted = rewrite_value(Kind::Css, "a:url(x)", &mut |_| Some("a b)\"".to_string()));
        assert_eq!(quoted.as_deref(), Some(r#"a:url("a b)\"")"#));
    }

    #[test]
    fn refresh_urls() {
        for (content, url) in [
            ("5; url=/next", Some("/next")),
            ("0;URL='/x' ", Some("/x")),
            ("3, /next", Some("/next")),
            ("1.5 ;  Url = \"a b\"", Some("a b")),
            ("0; url=", None),
            ("5", None),
            ("5;", None),
            ("url=/x", None),
            ("", None),
            ("x; url=/a", None),
            ("5x; url=/a", None),
            ("0; urlx", Some("urlx")),
            ("0; 'unterminated", Some("unterminated")),
        ] {
            let found = refresh_url(content).and_then(|(s, e)| content.get(s..e));
            assert_eq!(found, url, "{content:?}");
        }
        assert_eq!(
            rewritten(Kind::Refresh, "0;URL='next' ").as_deref(),
            Some("0;URL='https://e.com/d/next' ")
        );
    }

    #[test]
    fn the_pass_skips_what_is_not_a_url() {
        let mut dom = crate::parse(
            r#"<meta name=x content="5; url=/a"><meta http-equiv=Refresh content="5; url=/a"><div data=x background=y></div><td background=z>"#,
        );
        assert_eq!(dom.absolutize_urls(Some("https://e.com/")), 2);
        assert_eq!(
            dom.to_html(),
            r#"<meta name="x" content="5; url=/a"><meta http-equiv="Refresh" content="5; url=https://e.com/a"><div data="x" background="y"></div><td background="https://e.com/z"></td>"#
        );
    }
}
