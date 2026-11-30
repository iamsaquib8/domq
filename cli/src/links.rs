//! `broken-link`: relative URLs in a page that point at files the site does
//! not have, and `#fragment`s into other pages that have no such id
//! (reported as `missing-anchor`). Only the file system is consulted, never
//! the network.
//!
//! A URL is resolved as a static host would serve it: the query and
//! fragment are left off, `%XX` escapes are decoded, a directory (or a URL
//! ending in `/`) stands for its `index.html`, and a name without `.html`
//! may also be `NAME.html` ("pretty URLs"). Paths starting with `/` need a
//! site root (`--root`). What each path resolves to, and the ids of each
//! page linked into, are looked up once per run.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use domq::NodeRef;

use crate::lint::{Level, Raw, capped, is_anchor, percent_decode};

/// What a lint run knows about the site's files, shared by all its pages.
#[derive(Default)]
pub struct Site {
    /// `--root`: the directory that paths starting with `/` start from.
    root: Option<PathBuf>,
    /// `--encoding`, for reading pages that links point into.
    encoding: Option<String>,
    /// By path and whether the URL named a directory: the file served, or
    /// what was looked for instead.
    files: HashMap<(PathBuf, bool), Result<PathBuf, String>>,
    /// The ids and `<a name>`s of the pages that links point into (`None`
    /// when unreadable: then no fragment into it is reported).
    anchors: HashMap<PathBuf, Option<HashSet<String>>>,
}

/// Where a page's relative URLs resolve.
enum Base {
    /// Against this directory.
    Dir(PathBuf),
    /// Nowhere known (a `<base href="/x/">` without `--root`): only paths
    /// starting with `/` can be checked.
    Unknown,
    /// Against another site (a `<base href>` with a scheme): none can.
    Elsewhere,
}

impl Site {
    pub fn new(root: Option<&str>, encoding: Option<&str>) -> Site {
        Site {
            root: root.map(PathBuf::from),
            encoding: encoding.map(str::to_string),
            ..Site::default()
        }
    }

    /// `broken-link` and `missing-anchor` findings for the URLs of the page
    /// read from `file`, whose nodes are `order`.
    pub fn check(&mut self, file: &str, order: &[NodeRef<'_>], out: &mut Vec<Raw>) {
        let page_dir = Path::new(file).parent().unwrap_or(Path::new(""));
        let base_href = order
            .iter()
            .find(|n| n.tag_name() == Some("base") && n.has_attr("href"))
            .and_then(|n| n.attr("href"));
        let base = match base_href {
            None => Base::Dir(page_dir.to_path_buf()),
            Some(href) => self.base(page_dir, href),
        };
        if matches!(base, Base::Elsewhere) {
            return;
        }
        for node in order {
            let Some(tag) = node.tag_name() else {
                continue;
            };
            let at = node.source_range().map_or(0, |r| r.start);
            for &attr in url_attributes(*node, tag) {
                let Some(value) = node.attr(attr) else {
                    continue;
                };
                if attr == "srcset" {
                    for url in srcset_urls(value) {
                        self.check_url(&base, attr, url, at, out);
                    }
                } else {
                    self.check_url(&base, attr, value, at, out);
                }
            }
        }
    }

    /// Where relative URLs resolve under a `<base href>`.
    fn base(&self, page_dir: &Path, href: &str) -> Base {
        let href = href.trim_matches(|c: char| c.is_ascii_whitespace());
        if has_scheme(href) || href.starts_with("//") {
            return Base::Elsewhere;
        }
        let path = url_path(href);
        // The base's last segment names a document, not a directory.
        let dir = path
            .rfind('/')
            .and_then(|slash| path.get(..=slash))
            .unwrap_or("");
        match self.resolve(&Base::Dir(page_dir.to_path_buf()), dir) {
            Some(dir) => Base::Dir(dir),
            None => Base::Unknown,
        }
    }

    /// The file-system path of a URL's (decoded) path, if it can be known.
    fn resolve(&self, base: &Base, path: &str) -> Option<PathBuf> {
        match path.strip_prefix('/') {
            // At the site's root, `..` goes nowhere, as in a browser.
            Some(rest) => Some(join(self.root.as_deref()?, rest, true)),
            None => match base {
                Base::Dir(dir) => Some(join(dir, path, false)),
                Base::Unknown | Base::Elsewhere => None,
            },
        }
    }

    fn check_url(&mut self, base: &Base, attr: &str, url: &str, at: usize, out: &mut Vec<Raw>) {
        let url = url.trim_matches(|c: char| c.is_ascii_whitespace());
        if !is_local(url) {
            return;
        }
        let (before, fragment) = match url.split_once('#') {
            Some((before, fragment)) => (before, Some(fragment)),
            None => (url, None),
        };
        let path = url_path(before);
        // `?x` alone: this page again.
        if path.is_empty() {
            return;
        }
        let decoded = percent_decode(path).unwrap_or_else(|| path.to_string());
        let decoded = decoded.replace('\\', "/");
        let Some(target) = self.resolve(base, &decoded) else {
            return;
        };
        let names_dir = decoded.ends_with('/');
        match self.find(target, names_dir) {
            Err(looked_for) => out.push(Raw::new(
                at,
                Level::Error,
                "broken-link",
                format!("{attr}={:?} is a broken link ({looked_for})", capped(url)),
            )),
            Ok(file) => {
                if let Some(fragment) = fragment.filter(|f| is_anchor(f))
                    && crate::files::is_html(&file)
                    && !self.has_anchor(&file, fragment)
                {
                    out.push(Raw::new(
                        at,
                        Level::Warning,
                        "missing-anchor",
                        format!(
                            "link to {:?} has no target ({} has no such id or <a name>)",
                            capped(url),
                            file.display()
                        ),
                    ));
                }
            }
        }
    }

    /// The file a static host serves for `path`: the file itself, the
    /// `index.html` (or `index.htm`) of a directory, or `NAME.html` for a
    /// `NAME` without that extension. Else what was looked for, for the
    /// message.
    fn find(&mut self, path: PathBuf, names_dir: bool) -> Result<PathBuf, String> {
        let key = (path, names_dir);
        if let Some(found) = self.files.get(&key) {
            return found.clone();
        }
        let path = &key.0;
        let index = |dir: &Path| {
            ["index.html", "index.htm"]
                .into_iter()
                .map(|name| dir.join(name))
                .find(|p| p.is_file())
                .ok_or_else(|| format!("no {}", dir.join("index.html").display()))
        };
        let found = if names_dir || path.is_dir() {
            index(path)
        } else if path.is_file() {
            Ok(path.clone())
        } else if crate::files::is_html(path) {
            Err(format!("no {}", path.display()))
        } else {
            let mut html = OsString::from(path.as_os_str());
            html.push(".html");
            let html = PathBuf::from(html);
            if html.is_file() {
                Ok(html)
            } else if path.extension().is_some() {
                // `logo.png.html` is no likely target: do not name it.
                Err(format!("no {}", path.display()))
            } else {
                Err(format!("no {} or {}", path.display(), html.display()))
            }
        };
        self.files.insert(key, found.clone());
        found
    }

    /// Whether the page in `file` has an id or `<a name>` equal to
    /// `fragment`, as written or percent-decoded. An unreadable page has
    /// them all.
    fn has_anchor(&mut self, file: &Path, fragment: &str) -> bool {
        let encoding = self.encoding.as_deref();
        let anchors = self
            .anchors
            .entry(file.to_path_buf())
            .or_insert_with(|| anchors(file, encoding));
        let Some(anchors) = anchors else {
            return true;
        };
        anchors.contains(fragment) || percent_decode(fragment).is_some_and(|f| anchors.contains(&f))
    }
}

/// The ids and `<a name>`s of the page in `file`.
fn anchors(file: &Path, encoding: Option<&str>) -> Option<HashSet<String>> {
    let bytes = std::fs::read(file).ok()?;
    let html = domq::decode_with(&bytes, encoding).text;
    let dom = domq::parse(&html);
    let mut anchors = HashSet::new();
    for node in dom.nodes() {
        if let Some(id) = node.attr("id").filter(|id| !id.is_empty()) {
            anchors.insert(id.to_string());
        }
        if node.tag_name() == Some("a")
            && let Some(name) = node.attr("name").filter(|name| !name.is_empty())
        {
            anchors.insert(name.to_string());
        }
    }
    Some(anchors)
}

/// The attributes of `tag` that hold a URL of a file the page needs or
/// links to. (`<form action>` is left out: it names a server endpoint.)
fn url_attributes(node: NodeRef<'_>, tag: &str) -> &'static [&'static str] {
    match tag {
        "a" | "area" | "link" => &["href"],
        "img" | "source" => &["src", "srcset"],
        "video" => &["src", "poster"],
        "audio" | "embed" | "frame" | "iframe" | "script" | "track" => &["src"],
        "input"
            if node
                .attr("type")
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("image")) =>
        {
            &["src"]
        }
        "object" => &["data"],
        _ => &[],
    }
}

/// Whether `url` names a file of this site: not empty, not only a
/// `#fragment` (`missing-anchor` checks those), with no scheme
/// (`https:`, `mailto:`, `data:`), not `//host/...`, and no template
/// placeholder (`{{ }}`, `{% %}`, `${ }`, `<% %>`) in it.
fn is_local(url: &str) -> bool {
    !(url.is_empty()
        || url.starts_with('#')
        || url.starts_with("//")
        || has_scheme(url)
        || ["{{", "{%", "${", "<%"].iter().any(|t| url.contains(t)))
}

/// Whether `url` starts with a scheme: a letter, then letters, digits,
/// `+`, `-` or `.`, then `:`.
fn has_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// A URL without its query (and fragment, if it still has one).
fn url_path(url: &str) -> &str {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    url.get(..end).unwrap_or(url)
}

/// `base` and the `/`-separated `path` joined as URL paths join: empty and
/// `.` segments add nothing and `..` takes the last one off. Above `base`,
/// `..` is dropped when `clamp` (at a site's root) and kept otherwise.
fn join(base: &Path, path: &str, clamp: bool) -> PathBuf {
    let mut out = base.to_path_buf();
    let mut added = 0usize;
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." if added > 0 => {
                out.pop();
                added -= 1;
            }
            ".." if clamp => {}
            ".." => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                _ => out.push(".."),
            },
            segment => {
                out.push(segment);
                added += 1;
            }
        }
    }
    out
}

/// The URLs of a `srcset`, split as HTML's algorithm splits candidates: a
/// URL runs to whitespace (commas inside it, as in `c_fill,w_300`, are part
/// of it), and trailing commas end it; then its descriptors run to a comma
/// outside parentheses. (`domq`'s own `resolve_srcset` parses the same way.)
fn srcset_urls(srcset: &str) -> Vec<&str> {
    let mut urls = Vec::new();
    let mut rest = srcset;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return urls;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (url, after) = rest.split_at_checked(end).unwrap_or((rest, ""));
        if url.ends_with(',') {
            urls.push(url.trim_end_matches(','));
            rest = after;
            continue;
        }
        urls.push(url);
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
        rest = after.get(stop..).unwrap_or("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_urls() {
        for local in [
            "a.html",
            "./a",
            "../a",
            "/a",
            "a?x#y",
            "a/b:c",
            "café.html",
            "%7Ex",
        ] {
            assert!(is_local(local), "{local}");
        }
        for other in [
            "",
            "#x",
            "//cdn.example/x.js",
            "https://x",
            "HTTP://x",
            "mailto:a@b",
            "data:text/plain,x",
            "javascript:void(0)",
            "tel:+1",
            "{{ url }}/x",
            "/{% link a.md %}",
            "${base}/x.js",
            "<%= path %>",
        ] {
            assert!(!is_local(other), "{other}");
        }
        assert!(!has_scheme("1a:x") && !has_scheme("a b:x") && !has_scheme("no-colon"));
    }

    #[test]
    fn url_paths() {
        assert_eq!(url_path("a/b.html?q=1#x"), "a/b.html");
        assert_eq!(url_path("a#x?y"), "a");
        assert_eq!(url_path("?q"), "");
        assert_eq!(url_path("a"), "a");
    }

    #[test]
    fn joining_paths() {
        let join = |base: &str, path: &str, clamp: bool| join(Path::new(base), path, clamp);
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(join("site/blog", "a.html", false), p("site/blog/a.html"));
        assert_eq!(
            join("site/blog", "./x/../a.html", false),
            p("site/blog/a.html")
        );
        assert_eq!(
            join("site/blog", "../css/a.css", false),
            p("site/css/a.css")
        );
        assert_eq!(join("site", "../../a", false), p("../a"));
        assert_eq!(join("", "../a", false), p("../a"));
        assert_eq!(join("site", "a//b/", false), p("site/a/b"));
        // At the root, `..` goes nowhere.
        assert_eq!(join("public", "../../a.css", true), p("public/a.css"));
        assert_eq!(join("public", "x/../../a.css", true), p("public/a.css"));
    }

    #[test]
    fn srcset_candidates() {
        assert_eq!(srcset_urls("a.png 1x, b.png 2x"), ["a.png", "b.png"]);
        assert_eq!(
            srcset_urls("/c_fill,w_300/a.jpg 300w,/c_fill,w_600/a.jpg 600w"),
            ["/c_fill,w_300/a.jpg", "/c_fill,w_600/a.jpg"]
        );
        assert_eq!(srcset_urls("a.png,b.png"), ["a.png,b.png"]);
        assert_eq!(srcset_urls("a.png, b.png,, "), ["a.png", "b.png"]);
        assert_eq!(srcset_urls("a.png (x, y) 1x, b.png"), ["a.png", "b.png"]);
        assert_eq!(srcset_urls(" , "), Vec::<&str>::new());
        assert_eq!(srcset_urls("é.png 1x"), ["é.png"]);
    }
}
