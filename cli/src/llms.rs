//! `domq llms-txt DIR`: `llms.txt` and `llms-full.txt` for a built static
//! site, following the llms.txt proposal (<https://llmstxt.org>).
//!
//! `llms.txt` is an H1 with the site's name, a blockquote with its summary,
//! and H2 sections of `- [title](url): description` lines; a section named
//! `Optional` holds what an agent may skip. `llms-full.txt` has the same
//! heading and summary, then every page's main content as Markdown, each
//! under an H1 with its title and a `Source:` line.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, is_separator};

use domq::{Dom, MarkdownOptions};

use crate::args::LlmsOptions;
use crate::files;

/// The origin page URLs are resolved against when there is no
/// `--base-url`, and taken off again: `.invalid` is never a real host.
const PLACEHOLDER: &str = "https://domq.invalid";

/// What separates a page's own title from the site's name in `<title>`.
const TITLE_SEPARATORS: &[&str] = &[" | ", " - ", " – ", " — ", " · ", " :: ", " • "];

/// One page of the site.
struct Page {
    /// Its path in DIR, with `/` between directories.
    path: String,
    /// Its URL: after `--base-url`, or from `/`.
    url: String,
    /// `<title>` (the site's name taken off later), or the first `<h1>`.
    title: Option<String>,
    h1: Option<String>,
    description: Option<String>,
    site_name: Option<String>,
    markdown: String,
}

/// What `domq llms-txt` did, and its exit code.
pub struct Outcome {
    /// For stderr.
    pub messages: Vec<String>,
    pub code: u8,
}

/// `path` (under `root`) with `/` between its parts, without `root`.
fn relative(root: &Path, path: &str) -> Option<String> {
    let rel = Path::new(path).strip_prefix(root).ok()?;
    let parts: Vec<&str> = rel
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<_>>()?;
    Some(parts.join("/"))
}

/// A page's path in the site as a URL path (without the leading `/`):
/// `index.html` left off, and characters a URL cannot hold as they are
/// percent-encoded.
fn url_path(path: &str) -> String {
    let path = match path.rsplit_once('/') {
        Some((dir, "index.html" | "index.htm")) => format!("{dir}/"),
        None if matches!(path, "index.html" | "index.htm") => String::new(),
        _ => path.to_string(),
    };
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c.is_ascii_alphanumeric() || "-._~!$&'*+,;=:@/".contains(c) || !c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Whether `file` is an HTML page, by its extension.
fn is_page(file: &str) -> bool {
    Path::new(file)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// Whether `pattern` (`*` and `?` within a part, `**` for any number of
/// parts) matches `path` or one of the directories it is in.
pub(crate) fn path_matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<&str> = pattern
        .split(is_separator)
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if pattern.is_empty() {
        return false;
    }
    // `reach[j]`: the first `i` pattern parts can match the first `j` path
    // parts. One row per pattern part: O(pattern × path).
    let mut reach = vec![false; parts.len() + 1];
    reach[0] = true;
    for &p in &pattern {
        let mut next = vec![false; parts.len() + 1];
        for j in 0..=parts.len() {
            if p == "**" {
                // No part, or one more part after a match.
                next[j] = reach[j] || (j > 0 && next[j - 1]);
            } else if j > 0 {
                next[j] = reach[j - 1] && files::wildcard_match(p, parts[j - 1]);
            }
        }
        reach = next;
    }
    reach.iter().any(|&r| r)
}

/// The site's `robots` meta tag says not to index the page.
fn noindex(dom: &Dom) -> bool {
    dom.find_by_tag("meta").any(|m| {
        m.attr("name")
            .is_some_and(|n| n.eq_ignore_ascii_case("robots"))
            && m.attr("content").is_some_and(|c| {
                c.split([',', ' '])
                    .any(|t| t.eq_ignore_ascii_case("noindex") || t.eq_ignore_ascii_case("none"))
            })
    })
}

/// The page is a redirect: a `<meta http-equiv=refresh>` with a URL.
fn redirect(dom: &Dom) -> bool {
    dom.find_by_tag("meta").any(|m| {
        m.attr("http-equiv")
            .is_some_and(|v| v.eq_ignore_ascii_case("refresh"))
            && m.attr("content")
                .is_some_and(|c| c.to_ascii_lowercase().contains("url"))
    })
}

/// `text` on one line, whitespace collapsed.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Read and convert one page. `Ok(None)` for a page left out.
fn read_page(file: &str, path: &str, base: &str) -> Result<Option<Page>, String> {
    let html = crate::read_input(Some(file), None)?;
    let mut dom = domq::parse(&html);
    if noindex(&dom) || redirect(&dom) {
        return Ok(None);
    }
    let url_path = url_path(path);
    let url = format!("{base}{url_path}");
    let meta = dom.metadata();
    let h1 = dom
        .find_by_tag("h1")
        .next()
        .map(|h| one_line(&h.to_text()))
        .filter(|h| !h.is_empty());
    if !crate::narrow_to_main(&mut dom) {
        return Ok(None);
    }
    // Resolved against the page's URL, so links work out of context and
    // links within the page are known as such; without --base-url, against
    // a placeholder origin that is then taken off.
    let absolute = if base.starts_with('/') {
        format!("{PLACEHOLDER}{url}")
    } else {
        url.clone()
    };
    let mut options = MarkdownOptions::llm();
    options.base_url = Some(absolute);
    let mut markdown = dom.to_markdown_with(&options);
    if base.starts_with('/') {
        markdown = markdown.replace(&format!("({PLACEHOLDER}/"), "(/");
    }
    Ok(Some(Page {
        path: path.to_string(),
        url,
        title: meta.title.map(|t| one_line(&t)).filter(|t| !t.is_empty()),
        h1,
        description: meta
            .description
            .map(|d| one_line(&d))
            .filter(|d| !d.is_empty()),
        site_name: meta
            .site_name
            .map(|s| one_line(&s))
            .filter(|s| !s.is_empty()),
        markdown,
    }))
}

/// `title` split at its last separator: (page, site).
fn split_title(title: &str) -> Option<(&str, &str)> {
    TITLE_SEPARATORS
        .iter()
        .filter_map(|sep| title.rfind(sep).map(|at| (at, sep.len())))
        .max_by_key(|&(at, _)| at)
        .and_then(|(at, len)| Some((title.get(..at)?, title.get(at + len..)?)))
        .filter(|(page, site)| !page.trim().is_empty() && !site.trim().is_empty())
}

/// The site's name as most titles end with it (`Intro | My Site`), if at
/// least two titles and half of them do.
fn shared_suffix(titles: &[&str]) -> Option<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for title in titles {
        if let Some((_, site)) = split_title(title) {
            *counts.entry(site).or_insert(0) += 1;
        }
    }
    let (site, count) = counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))?;
    (count >= 2 && count * 2 >= titles.len()).then(|| site.to_string())
}

/// `text` as Markdown link text: brackets and backslashes escaped.
fn link_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '[' | ']' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A directory name as a section heading: `user-guide` → `User guide`.
fn section_name(dir: &str) -> String {
    let words = dir.replace(['-', '_'], " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Pages".to_string(),
    }
}

/// Write `llms.txt` and `llms-full.txt` for the site `opts` names.
pub fn run(opts: &LlmsOptions) -> Outcome {
    let mut messages = Vec::new();
    let fail = |messages: Vec<String>| Outcome { messages, code: 2 };
    let root = Path::new(&opts.dir);
    if !root.is_dir() {
        return fail(vec![format!("{}: not a directory", opts.dir)]);
    }
    let base = match &opts.base_url {
        Some(url) if url.ends_with('/') => url.clone(),
        Some(url) => format!("{url}/"),
        None => "/".to_string(),
    };

    // The pages, in the order the arguments give them, each file once.
    let mut files: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let args: Vec<String> = if opts.pages.is_empty() {
        vec![opts.dir.clone()]
    } else {
        opts.pages
            .iter()
            .map(|p| root.join(p).to_string_lossy().into_owned())
            .collect()
    };
    let mut unreadable = 0;
    for arg in &args {
        let expanded = files::expand(arg);
        for e in expanded.errors {
            messages.push(e);
            unreadable += 1;
        }
        // A pattern matches every kind of file: only pages count.
        let mut found: Vec<(String, String)> = expanded
            .files
            .into_iter()
            .filter(|file| is_page(file))
            .filter_map(|file| relative(root, &file).map(|rel| (url_path(&rel), file)))
            .collect();
        found.sort();
        for (_, file) in found {
            let Some(rel) = relative(root, &file) else {
                continue;
            };
            let skipped = matches!(rel.as_str(), "404.html" | "404/index.html")
                || opts.exclude.iter().any(|p| path_matches(p, &rel));
            if !skipped && seen.insert(rel.clone()) {
                files.push((file, rel));
            }
        }
    }

    let mut pages: Vec<Page> = Vec::new();
    for (file, rel) in &files {
        match read_page(file, rel, &base) {
            Ok(Some(page)) => pages.push(page),
            Ok(None) => {}
            Err(e) => {
                messages.push(e);
                unreadable += 1;
            }
        }
    }
    if pages.is_empty() {
        messages.push(format!("no pages to list in '{}'", opts.dir));
        return fail(messages);
    }

    // The home page, listed or not, names and describes the site.
    let home = ["index.html", "index.htm"]
        .iter()
        .map(|name| root.join(name))
        .find(|p| p.is_file())
        .and_then(|p| crate::read_input(p.to_str(), None).ok())
        .map(|html| domq::parse(&html).metadata());
    let titles: Vec<&str> = pages.iter().filter_map(|p| p.title.as_deref()).collect();
    let suffix = shared_suffix(&titles);
    let site = opts
        .title
        .clone()
        .or_else(|| home.as_ref().and_then(|m| m.site_name.clone()))
        .or_else(|| pages.iter().find_map(|p| p.site_name.clone()))
        .or_else(|| suffix.clone())
        .or_else(|| home.as_ref().and_then(|m| m.title.clone()))
        .map(|s| one_line(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            root.canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| opts.dir.clone())
        });
    let summary = opts
        .description
        .clone()
        .or_else(|| home.as_ref().and_then(|m| m.description.clone()))
        .map(|d| one_line(&d))
        .filter(|d| !d.is_empty());

    // Each page's title: <title> without the site's name, or <h1>, or its
    // path.
    let title_of = |page: &Page| -> String {
        let title = page.title.as_deref().map(|t| {
            match (split_title(t), suffix.as_deref().or(Some(site.as_str()))) {
                (Some((own, name)), Some(shared)) if name == shared => own.trim().to_string(),
                _ => t.to_string(),
            }
        });
        title
            .filter(|t| *t != site || page.h1.is_none())
            .or_else(|| page.h1.clone())
            .unwrap_or_else(|| page.url.clone())
    };

    // Sections: a top-level directory with several pages is one, the rest
    // are "Pages", and --optional pages go last, under "Optional".
    let first_dir = |page: &Page| -> Option<String> {
        let path = url_path(&page.path);
        let (dir, rest) = path.split_once('/')?;
        (!rest.is_empty()).then(|| dir.to_string())
    };
    let mut per_dir: HashMap<String, usize> = HashMap::new();
    for page in &pages {
        if let Some(dir) = first_dir(page) {
            *per_dir.entry(dir).or_insert(0) += 1;
        }
    }
    let mut sections: Vec<(String, Vec<&Page>)> = Vec::new();
    let mut optional: Vec<&Page> = Vec::new();
    for page in &pages {
        if opts.optional.iter().any(|p| path_matches(p, &page.path)) {
            optional.push(page);
            continue;
        }
        let name = match first_dir(page) {
            Some(dir) if per_dir.get(&dir).copied().unwrap_or(0) > 1 => section_name(&dir),
            _ => "Pages".to_string(),
        };
        match sections.iter_mut().find(|(n, _)| *n == name) {
            Some((_, list)) => list.push(page),
            None => sections.push((name, vec![page])),
        }
    }
    if !optional.is_empty() {
        sections.push(("Optional".to_string(), optional));
    }

    let mut head = format!("# {site}\n\n");
    if let Some(summary) = &summary {
        head.push_str(&format!("> {summary}\n\n"));
    }
    let mut index = head.clone();
    for (name, list) in &sections {
        index.push_str(&format!("## {name}\n\n"));
        for page in list {
            index.push_str(&format!("- [{}]({})", link_text(&title_of(page)), page.url));
            if let Some(d) = page
                .description
                .as_deref()
                .filter(|d| Some(*d) != summary.as_deref())
            {
                index.push_str(&format!(": {d}"));
            }
            index.push('\n');
        }
        index.push('\n');
    }
    let mut full = head;
    for (_, list) in &sections {
        for page in list {
            let markdown = page.markdown.trim();
            let (heading, body) = match markdown.strip_prefix("# ") {
                Some(rest) => match rest.split_once('\n') {
                    Some((heading, body)) => (heading.trim().to_string(), body.trim()),
                    None => (rest.trim().to_string(), ""),
                },
                None => (title_of(page), markdown),
            };
            full.push_str(&format!("# {heading}\n\nSource: {}\n\n", page.url));
            if !body.is_empty() {
                full.push_str(body);
                full.push_str("\n\n");
            }
        }
    }
    let index = format!("{}\n", index.trim_end());
    let full = format!("{}\n", full.trim_end());

    let out_dir = Path::new(opts.output.as_deref().unwrap_or(&opts.dir));
    if let Err(e) = fs::create_dir_all(out_dir) {
        messages.push(format!("creating {}: {e}", out_dir.display()));
        return fail(messages);
    }
    let (index_path, full_path) = (out_dir.join("llms.txt"), out_dir.join("llms-full.txt"));
    for (path, text) in [(&index_path, &index), (&full_path, &full)] {
        if let Err(e) = fs::write(path, text) {
            messages.push(format!("writing {}: {e}", path.display()));
            return fail(messages);
        }
    }
    let count = pages.len();
    messages.push(format!(
        "wrote {} and {} ({count} page{})",
        index_path.display(),
        full_path.display(),
        if count == 1 { "" } else { "s" }
    ));
    Outcome {
        messages,
        code: u8::from(unreadable > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_of_pages() {
        for (path, url) in [
            ("index.html", ""),
            ("docs/index.html", "docs/"),
            ("docs/intro/index.htm", "docs/intro/"),
            ("about.html", "about.html"),
            ("a b/(x).html", "a%20b/%28x%29.html"),
            ("100%.html", "100%25.html"),
            ("café/index.html", "café/"),
        ] {
            assert_eq!(url_path(path), url, "{path}");
        }
    }

    #[test]
    fn path_patterns() {
        for (pattern, path) in [
            ("blog", "blog/2024/post/index.html"),
            ("blog/**", "blog/index.html"),
            ("**/tags/**", "blog/tags/rust/index.html"),
            ("*.html", "about.html"),
            ("docs/*/index.html", "docs/intro/index.html"),
            ("./404.html", "404.html"),
        ] {
            assert!(path_matches(pattern, path), "{pattern} {path}");
        }
        for (pattern, path) in [
            ("blog", "blogroll/index.html"),
            ("docs/*/index.html", "docs/a/b/index.html"),
            ("**/tags", "tags.html"),
            ("", "index.html"),
        ] {
            assert!(!path_matches(pattern, path), "{pattern} {path}");
        }
    }

    #[test]
    fn site_names_in_titles() {
        assert_eq!(split_title("Intro | My Site"), Some(("Intro", "My Site")));
        assert_eq!(split_title("A - B - Docs"), Some(("A - B", "Docs")));
        assert_eq!(split_title("Plain"), None);
        assert_eq!(
            shared_suffix(&["Intro | Site", "Setup | Site", "Home"]).as_deref(),
            Some("Site")
        );
        assert_eq!(shared_suffix(&["Intro | Site", "A", "B", "C"]), None);
        assert_eq!(section_name("user-guide"), "User guide");
        assert_eq!(link_text("a [b] \\c"), "a \\[b\\] \\\\c");
    }
}
