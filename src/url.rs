//! Zero-dependency URL reference resolution (RFC 3986 §5.2) and `srcset`
//! parsing — enough to turn the relative links of a page into absolute ones
//! without pulling in a URL crate.
//!
//! This is *reference resolution*, not a URL parser: it does not validate,
//! and it normalizes only a few things. Like a browser, it ignores leading
//! and trailing whitespace (and control characters), drops tabs and line
//! breaks inside a URL, reads `\` as `/` in `http`, `https`, `ftp`, `ws`,
//! `wss` and `file` URLs, lower-cases the scheme and (in those schemes) the
//! host, reads `%2e` as `.` in dot segments, and percent-encodes spaces. It
//! does not encode other characters, convert international hosts to punycode,
//! or drop default ports.

use alloc::string::String;
use alloc::vec::Vec;

/// Resolve `reference` against `base`, following RFC 3986 §5.2 (the algorithm
/// browsers use for `href` and `src`).
///
/// Leading and trailing whitespace is ignored and tabs and line breaks inside
/// either URL are dropped, as in a browser. An absolute `reference` (one with
/// a scheme, such as `https:` or `mailto:`) needs no base. If `base` has no
/// scheme (it is itself relative, or empty) a relative `reference` has
/// nothing to anchor to, and is returned cleaned up but otherwise unchanged.
///
/// `.` and `..` path segments are removed, `%2e` counting as `.` in them. An
/// *opaque* path — a scheme other than the special ones below, with no `//`
/// and a path not starting with `/`, as in `data:`, `mailto:`,
/// `javascript:` or `urn:` URLs — is not made of segments and is kept as
/// written. The result's scheme is lower-cased, and its host too in the
/// special schemes (other hosts are opaque, as in a browser); spaces in its
/// path (unless opaque), query and fragment become `%20`.
///
/// In the *special* schemes `http`, `https`, `ftp`, `ws`, `wss` and `file`,
/// browsers read a backslash as a slash, so `\\evil.example\x` or
/// `/\evil.example/x` on an `https` page leads to another host. Likewise,
/// every `\` before the query (`?`) or fragment (`#`) of such a URL — the
/// reference when its own scheme is special, or a relative reference against
/// a special-scheme base — becomes `/` here, even when `base` is schemeless.
/// And a reference in the base's special scheme with no `//`, such as
/// `https:foo` on an `https` page, is relative.
///
/// This covers what pages commonly contain, not the whole WHATWG URL
/// standard. Where it deliberately differs from a browser (and from the `url`
/// crate, which `tests/url_properties.rs` compares against):
///
/// - Characters other than a space are not percent-encoded: `a<b>` stays
///   `a<b>`, where a browser writes `a%3Cb%3E`, and a non-ASCII path or host
///   is not UTF-8 encoded.
/// - International hosts are not converted to punycode:
///   `https://bücher.example/` keeps its host as written.
/// - Default ports are kept: `https://example.com:443/a` does not lose `:443`.
/// - An empty path after a host stays empty (`https://example.com`, where a
///   browser adds `/`), and so does an empty host (`http:///x`, a browser's
///   `http://x/`).
/// - A special scheme with no `//` that differs from the base's is kept as
///   written (`http:foo` on an `https` page, a browser's `http://foo/`).
///
/// The differential test normalizes only the empty path after a host and an
/// explicit default port, and it generates only characters both sides encode
/// the same way.
///
/// ```
/// use domq::resolve_url;
///
/// let base = "https://example.com/blog/post.html?x=1";
/// assert_eq!(resolve_url(base, "../img/a.png"), "https://example.com/img/a.png");
/// assert_eq!(resolve_url(base, "/about"), "https://example.com/about");
/// assert_eq!(resolve_url(base, "#top"), "https://example.com/blog/post.html?x=1#top");
/// assert_eq!(resolve_url(base, "//cdn.example.com/x.js"), "https://cdn.example.com/x.js");
/// assert_eq!(resolve_url(base, " mailto:hi@example.com "), "mailto:hi@example.com");
/// // A relative base cannot anchor anything:
/// assert_eq!(resolve_url("/docs/", "a.html"), "a.html");
/// // `\` is `/` in http(s) URLs, as in a browser:
/// assert_eq!(resolve_url(base, "/\\evil.example/x"), "https://evil.example/x");
/// // Normalized as a browser would:
/// assert_eq!(resolve_url(base, "HTTPS://CDN.Example.com/a b"), "https://cdn.example.com/a%20b");
/// assert_eq!(resolve_url(base, "%2e%2e/x"), "https://example.com/x");
/// assert_eq!(resolve_url(base, "https:x"), "https://example.com/blog/x");
/// // Opaque paths are kept:
/// assert_eq!(resolve_url(base, "data:text/plain,a/../b"), "data:text/plain,a/../b");
/// ```
pub fn resolve_url(base: &str, reference: &str) -> String {
    let base = slashes(clean(base), None);
    let base_scheme = scheme(&base);
    let reference = slashes(clean(reference), base_scheme);
    let mut b = Parts::split(&base);
    // The base's own dot segments go first, so its directory is right
    // (`/a/%2e%2e` is `/`, whose directory is `/`, not `/a/`).
    if !b.is_opaque() {
        b.path = remove_dot_segments(&b.path);
    }
    let mut r = Parts::split(&reference);
    // `https:foo` on an `https` page is relative (RFC 3986's non-strict
    // reading), but browsers only read it so in the special schemes.
    if r.authority.is_none()
        && let (Some(rs), Some(bs)) = (r.scheme, b.scheme)
        && is_special(rs)
        && rs.eq_ignore_ascii_case(bs)
    {
        r.scheme = None;
    }
    // An absolute reference needs no base; a relative one cannot be anchored
    // to a base without a scheme.
    if r.scheme.is_none() && b.scheme.is_none() {
        return reference;
    }

    let mut t = Parts {
        scheme: b.scheme,
        authority: b.authority,
        path: r.path,
        query: r.query,
        fragment: r.fragment,
    };
    if r.scheme.is_some() {
        t.scheme = r.scheme;
        t.authority = r.authority;
    } else if r.authority.is_some() {
        t.authority = r.authority;
    } else if t.path.is_empty() {
        t.path = b.path;
        t.query = r.query.or(b.query);
    } else if !t.path.starts_with('/') {
        let mut merged = String::new();
        if b.authority.is_some() && b.path.is_empty() {
            merged.push('/');
        } else if let Some(dir) = b.path.rfind('/').and_then(|i| b.path.get(..=i)) {
            merged.push_str(dir);
        }
        merged.push_str(&t.path);
        t.path = merged;
    }
    // An opaque path (`data:…`, `mailto:…`) is not made of segments.
    let opaque = t.is_opaque();
    if !opaque {
        t.path = remove_dot_segments(&t.path);
    }
    t.join(opaque)
}

/// Resolve every URL in a `srcset` attribute value (`"a.png 1x, b.png 2x"`)
/// against `base` with [`resolve_url`], keeping each candidate's descriptor.
///
/// Candidates are split as the HTML standard's `srcset` parser does: a URL is
/// a run of non-whitespace (so URLs containing commas survive), trailing commas
/// end a candidate, descriptors run to the next comma outside parentheses, and
/// empty candidates are dropped. The result is normalized to
/// `"url descriptor, url descriptor"`.
///
/// ```
/// use domq::resolve_srcset;
///
/// assert_eq!(
///     resolve_srcset("https://x.dev/p/", "a.png 1x, /b.png 2x"),
///     "https://x.dev/p/a.png 1x, https://x.dev/b.png 2x",
/// );
/// // Commas inside URLs are not separators:
/// assert_eq!(
///     resolve_srcset("https://x.dev/", "/c_fill,w_300/a.jpg 300w,/c_fill,w_600/a.jpg 600w"),
///     "https://x.dev/c_fill,w_300/a.jpg 300w, https://x.dev/c_fill,w_600/a.jpg 600w",
/// );
/// ```
pub fn resolve_srcset(base: &str, srcset: &str) -> String {
    let mut out = String::new();
    for (url, descriptor) in srcset_candidates(srcset) {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(&resolve_url(base, url));
        if !descriptor.is_empty() {
            out.push(' ');
            out.push_str(descriptor);
        }
    }
    out
}

/// The `(url, descriptor)` candidates of a `srcset` value, per the HTML
/// standard's parsing algorithm (see [`resolve_srcset`]). The descriptor is
/// trimmed and may be empty.
pub(crate) fn srcset_candidates(srcset: &str) -> Srcset<'_> {
    Srcset { rest: srcset }
}

/// Iterator over `srcset` candidates; see [`srcset_candidates`].
pub(crate) struct Srcset<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Srcset<'a> {
    type Item = (&'a str, &'a str);

    fn next(&mut self) -> Option<(&'a str, &'a str)> {
        let rest = self
            .rest
            .trim_start_matches(|c: char| is_ascii_space(c) || c == ',');
        if rest.is_empty() {
            self.rest = "";
            return None;
        }
        // Non-empty and not starting with whitespace or a comma, so the URL is
        // at least one character long: every call makes progress.
        let end = rest.find(is_ascii_space).unwrap_or(rest.len());
        let (url, after) = rest.split_at_checked(end).unwrap_or((rest, ""));
        if url.ends_with(',') {
            self.rest = after;
            return Some((url.trim_end_matches(','), ""));
        }
        let mut depth = 0u32;
        let mut stop = after.len();
        for (i, c) in after.char_indices() {
            match c {
                '(' => depth = depth.saturating_add(1),
                ')' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    stop = i;
                    break;
                }
                _ => {}
            }
        }
        let (descriptor, tail) = after.split_at_checked(stop).unwrap_or((after, ""));
        self.rest = tail.strip_prefix(',').unwrap_or(tail);
        Some((url, descriptor.trim_matches(is_ascii_space)))
    }
}

pub(crate) fn is_ascii_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

/// The click IDs of Google, Meta and Microsoft ads, which (with `utm_*`
/// campaign tags) [`strip_tracking`] removes.
const CLICK_IDS: &[&str] = &["gclid", "dclid", "gbraid", "wbraid", "fbclid", "msclkid"];

/// Whether a query parameter (`key=value`, or a bare `key`) is a tracking
/// parameter: `utm_*` or one of [`CLICK_IDS`], ASCII case-insensitively.
fn is_tracking(param: &str) -> bool {
    let key = param.split('=').next().unwrap_or("");
    key.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("utm_"))
        || CLICK_IDS.iter().any(|id| key.eq_ignore_ascii_case(id))
}

/// `url` without its tracking parameters (`utm_*` and [`CLICK_IDS`]), or
/// `None` when it has none. Empty parameters (`a=1&&b=2`) go with them, and
/// the `?` too when nothing is left; the fragment is kept.
pub(crate) fn strip_tracking(url: &str) -> Option<String> {
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (url, None),
    };
    let (path, query) = rest.split_once('?')?;
    if !query.split('&').any(is_tracking) {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    out.push_str(path);
    let kept = query
        .split('&')
        .filter(|p| !p.is_empty() && !is_tracking(p));
    for (i, param) in kept.enumerate() {
        out.push(if i == 0 { '?' } else { '&' });
        out.push_str(param);
    }
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

/// Whether a URL is a `javascript:` URL (scheme compared ASCII
/// case-insensitively, after the clean-up browsers apply).
pub(crate) fn is_javascript(url: &str) -> bool {
    let url = clean(url);
    url.get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("javascript:"))
}

/// Strip leading/trailing C0 controls and spaces, and remove ASCII tabs and
/// newlines anywhere (the WHATWG URL parser's pre-processing).
pub(crate) fn clean(url: &str) -> String {
    url.trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect()
}

/// A URL on its own, cleaned up as [`resolve_url`] does with a relative
/// reference it cannot anchor: [`clean`], and `\` read as `/` if its scheme
/// is special.
pub(crate) fn normalize(url: &str) -> String {
    slashes(clean(url), None)
}

/// Where `url`'s query or fragment starts (its length if it has neither).
fn path_end(url: &str) -> usize {
    // Byte and char loops, here and in `slashes`, rather than `['?', '#']` and
    // `str::replace`: those generic instances are shared with code the wasm
    // bindings use, and another caller changes how they inline there.
    url.bytes()
        .position(|b| matches!(b, b'?' | b'#'))
        .unwrap_or(url.len())
}

/// The scheme of `url`, if it has one: an RFC 3986 scheme followed by `:`,
/// ahead of any `?` or `#` (where [`Parts::split`] finds it).
fn scheme(url: &str) -> Option<&str> {
    let (scheme, _) = url.get(..path_end(url))?.split_once(':')?;
    is_scheme(scheme).then_some(scheme)
}

/// Whether `scheme` is one of the WHATWG URL standard's special schemes, in
/// which browsers read `\` as `/`.
fn is_special(scheme: &str) -> bool {
    ["http", "https", "ftp", "ws", "wss", "file"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(scheme))
}

/// `url` with every `\` ahead of its query or fragment turned into `/` when
/// its scheme — or, if it has none, `base_scheme` — is special.
fn slashes(url: String, base_scheme: Option<&str>) -> String {
    if !scheme(&url).or(base_scheme).is_some_and(is_special) {
        return url;
    }
    match url.split_at_checked(path_end(&url)) {
        Some((head, tail)) if head.contains('\\') => {
            let mut out: String = head
                .chars()
                .map(|c| if c == '\\' { '/' } else { c })
                .collect();
            out.push_str(tail);
            out
        }
        _ => url,
    }
}

struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: String,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

impl<'a> Parts<'a> {
    fn split(s: &'a str) -> Parts<'a> {
        let (s, fragment) = match s.split_once('#') {
            Some((a, f)) => (a, Some(f)),
            None => (s, None),
        };
        let (s, query) = match s.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (s, None),
        };
        let (scheme, rest) = match s.split_once(':') {
            Some((scheme, rest)) if is_scheme(scheme) => (Some(scheme), rest),
            _ => (None, s),
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(r) => {
                let end = r.find('/').unwrap_or(r.len());
                let (authority, path) = r.split_at_checked(end).unwrap_or((r, ""));
                (Some(authority), path)
            }
            None => (None, rest),
        };
        Parts {
            scheme,
            authority,
            path: String::from(path),
            query,
            fragment,
        }
    }

    /// Whether the path is *opaque*, as in `data:`, `mailto:`, `javascript:`
    /// or `urn:` URLs: a non-special scheme with no authority and a path that
    /// does not start with `/`.
    fn is_opaque(&self) -> bool {
        self.authority.is_none()
            && !self.path.starts_with('/')
            && self.scheme.is_some_and(|s| !is_special(s))
    }

    /// The URL as a string, normalized as browsers serialize it: the scheme
    /// lower-cased, the host too in special schemes (other hosts are opaque),
    /// and spaces percent-encoded, except in the path if it is `opaque`.
    fn join(&self, opaque: bool) -> String {
        let mut out = String::new();
        let special = self.scheme.is_some_and(is_special);
        if let Some(s) = self.scheme {
            out.push_str(s);
            out.make_ascii_lowercase(); // only the scheme so far
            out.push(':');
        }
        if let Some(a) = self.authority {
            out.push_str("//");
            // The user name and password, up to the last `@`, keep their case.
            let host = a.rfind('@').map_or(0, |at| at + 1);
            let host = out.len() + host;
            out.push_str(a);
            if special && let Some(host) = out.get_mut(host..) {
                host.make_ascii_lowercase();
            }
        }
        if opaque {
            out.push_str(&self.path);
        } else {
            // Without a host, a path starting `//` would read back as one:
            // `/.` keeps it a path, as browsers serialize it.
            if self.authority.is_none() && self.path.starts_with("//") {
                out.push_str("/.");
            }
            push_spaces_encoded(&mut out, &self.path);
        }
        if let Some(q) = self.query {
            out.push('?');
            push_spaces_encoded(&mut out, q);
        }
        if let Some(f) = self.fragment {
            out.push('#');
            push_spaces_encoded(&mut out, f);
        }
        out
    }
}

/// Push `s` with each space as `%20`, as browsers encode spaces in the path,
/// query and fragment.
fn push_spaces_encoded(out: &mut String, s: &str) {
    out.push_str(&s.replace(' ', "%20"));
}

/// `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`
fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// RFC 3986 §5.2.4, segment-wise. As in browsers, `%2e` (in any case) counts
/// as a `.` in a dot segment, so `%2e%2e` and `.%2E` are `..`.
fn remove_dot_segments(path: &str) -> String {
    let (absolute, body) = match path.strip_prefix('/') {
        Some(body) => (true, body),
        None => (false, path),
    };
    let mut out: Vec<&str> = Vec::new();
    let mut segments = body.split('/').peekable();
    while let Some(seg) = segments.next() {
        match strip_dot(seg) {
            Some("") => {}
            Some(rest) if strip_dot(rest) == Some("") => {
                out.pop();
            }
            _ => {
                out.push(seg);
                continue;
            }
        }
        if segments.peek().is_none() {
            out.push(""); // keep the trailing slash: "a/b/.." -> "a/"
        }
    }
    let mut joined = String::with_capacity(path.len());
    if absolute {
        joined.push('/');
    }
    for (i, seg) in out.iter().enumerate() {
        if i > 0 {
            joined.push('/');
        }
        joined.push_str(seg);
    }
    joined
}

/// `segment` after a leading `.` or `%2e` (any case), if it starts with one.
fn strip_dot(segment: &str) -> Option<&str> {
    segment.strip_prefix('.').or_else(|| {
        segment
            .get(..3)
            .filter(|dot| dot.eq_ignore_ascii_case("%2e"))
            .and_then(|_| segment.get(3..))
    })
}
