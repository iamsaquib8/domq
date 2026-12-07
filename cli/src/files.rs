//! The files a `domq lint FILE` argument stands for: a directory is walked
//! for HTML files, and a glob pattern (`*`, `?`, `**`) is expanded here,
//! not by the shell, so it works the same in every shell and on Windows.

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf, is_separator};

/// The files of one argument, sorted, and what went wrong finding them.
#[derive(Debug, Default)]
pub struct Expanded {
    pub files: Vec<String>,
    pub errors: Vec<String>,
}

/// Expand one argument:
///
/// - an existing directory: every `.html` / `.htm` file in it, at any depth;
/// - a path that does not exist and has a `*` or `?`: the files and
///   directories the pattern matches (directories are walked as above);
/// - anything else: itself, so that reading it reports what is wrong.
///
/// Names starting with `.` are skipped while walking, and by wildcards that
/// do not start with `.` themselves; symbolic links to directories are not
/// followed by a walk or `**`, so a link loop cannot trap them.
pub fn expand(arg: &str) -> Expanded {
    let mut expanded = Expanded::default();
    let mut found = Vec::new();
    let mut visited = HashSet::new();
    match fs::metadata(arg) {
        Ok(meta) if meta.is_dir() => {
            walk(
                PathBuf::from(arg),
                &mut found,
                &mut expanded.errors,
                &mut visited,
            );
            if found.is_empty() && expanded.errors.is_empty() {
                expanded
                    .errors
                    .push(format!("no .html or .htm files in '{arg}'"));
            }
        }
        Err(_) if arg.contains(['*', '?']) => {
            let (base, segments) = split_pattern(arg);
            let mut matched = Vec::new();
            glob(
                PathBuf::from(base),
                &segments,
                &mut matched,
                &mut expanded.errors,
            );
            for path in matched {
                match fs::metadata(readable(&path)) {
                    Ok(m) if m.is_dir() => {
                        walk(path, &mut found, &mut expanded.errors, &mut visited);
                    }
                    Ok(m) if m.is_file() => found.push(path),
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => push_read_error(&mut expanded.errors, &path, &e),
                }
            }
            if found.is_empty() && expanded.errors.is_empty() {
                expanded.errors.push(format!("no files match '{arg}'"));
            }
        }
        _ => {
            expanded.files.push(arg.to_string());
            return expanded;
        }
    }
    found.sort();
    found.dedup();
    for path in found {
        match path.into_os_string().into_string() {
            Ok(file) => expanded.files.push(file),
            Err(name) => expanded.errors.push(format!(
                "skipping {}: not a UTF-8 path",
                name.to_string_lossy()
            )),
        }
    }
    expanded
}

/// The file called `name` in the current directory (as `name`) or else in
/// the nearest parent directory that has one (as an absolute path).
pub fn find_upward(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_file() {
        return Some(PathBuf::from(name));
    }
    let cwd = std::env::current_dir().ok()?;
    cwd.ancestors()
        .skip(1)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// `dir`, or the current directory for the empty path (so that the paths
/// found in it have no `./` in front).
fn readable(dir: &Path) -> &Path {
    if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    }
}

pub(crate) fn is_html(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// What a directory entry is; `LinkedDir` is a symbolic link to a directory.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    LinkedDir,
    Other,
}

fn push_read_error(errors: &mut Vec<String>, path: &Path, err: &std::io::Error) {
    let msg = format!("reading {}: {err}", path.display());
    if !errors.contains(&msg) {
        errors.push(msg);
    }
}

/// The entries of `dir`: name, path and kind.
fn entries(dir: &Path, errors: &mut Vec<String>) -> std::io::Result<Vec<(String, PathBuf, Kind)>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(readable(dir))? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                push_read_error(errors, readable(dir), &e);
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = dir.join(entry.file_name());
        let kind = match entry.file_type() {
            Ok(t) if t.is_dir() => Kind::Dir,
            Ok(t) if t.is_file() => Kind::File,
            Ok(t) if t.is_symlink() => match fs::metadata(&path) {
                Ok(m) if m.is_dir() => Kind::LinkedDir,
                Ok(m) if m.is_file() => Kind::File,
                Ok(_) => Kind::Other,
                Err(e) if e.kind() == ErrorKind::NotFound => Kind::Other,
                Err(e) => {
                    push_read_error(errors, &path, &e);
                    continue;
                }
            },
            Ok(_) => Kind::Other,
            Err(e) => {
                push_read_error(errors, &path, &e);
                continue;
            }
        };
        out.push((name, path, kind));
    }
    Ok(out)
}

/// Every HTML file under `dir`, skipping hidden entries and not following
/// links to directories.
fn walk(
    dir: PathBuf,
    found: &mut Vec<PathBuf>,
    errors: &mut Vec<String>,
    visited: &mut HashSet<PathBuf>,
) {
    let mut pending = vec![dir];
    while let Some(dir) = pending.pop() {
        if !visited.insert(dir.clone()) {
            continue;
        }
        let list = match entries(&dir, errors) {
            Ok(list) => list,
            Err(e) => {
                push_read_error(errors, readable(&dir), &e);
                continue;
            }
        };
        for (name, path, kind) in list {
            if name.starts_with('.') {
                continue;
            }
            match kind {
                Kind::Dir => pending.push(path),
                Kind::File if is_html(&path) => found.push(path),
                _ => {}
            }
        }
    }
}

/// Split a pattern into the directory before its first wildcard (with its
/// trailing separator, or empty) and the path segments from there on, with
/// runs of `**` merged.
fn split_pattern(pattern: &str) -> (&str, Vec<&str>) {
    let mut segment_start = 0;
    for (i, c) in pattern.char_indices() {
        if is_separator(c) {
            segment_start = i + c.len_utf8();
        } else if c == '*' || c == '?' {
            break;
        }
    }
    let base = pattern.get(..segment_start).unwrap_or("");
    let rest = pattern.get(segment_start..).unwrap_or("");
    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split(is_separator).filter(|s| !s.is_empty()) {
        if !(segment == "**" && segments.last() == Some(&"**")) {
            segments.push(segment);
        }
    }
    (base, segments)
}

/// The paths under `dir` that `segments` match, into `out`.
fn glob(dir: PathBuf, segments: &[&str], out: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    let Some((&segment, rest)) = segments.split_first() else {
        out.push(dir);
        return;
    };
    if segment == "**" {
        // No directory at all, or one more (not hidden, not a link) and
        // `**` again.
        glob(dir.clone(), rest, out, errors);
        match entries(&dir, errors) {
            Ok(list) => {
                for (name, path, kind) in list {
                    if kind == Kind::Dir && !name.starts_with('.') {
                        glob(path, segments, out, errors);
                    }
                }
            }
            Err(e) => push_read_error(errors, readable(&dir), &e),
        }
    } else if !segment.contains(['*', '?']) {
        let path = dir.join(segment);
        if rest.is_empty() {
            match fs::symlink_metadata(&path) {
                Ok(_) => out.push(path),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => push_read_error(errors, &path, &e),
            }
        } else {
            match fs::metadata(&path) {
                Ok(m) if m.is_dir() => glob(path, rest, out, errors),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => push_read_error(errors, &path, &e),
            }
        }
    } else {
        match entries(&dir, errors) {
            Ok(list) => {
                for (name, path, kind) in list {
                    if (name.starts_with('.') && !segment.starts_with('.'))
                        || !wildcard_match(segment, &name)
                    {
                        continue;
                    }
                    if rest.is_empty() {
                        out.push(path);
                    } else if matches!(kind, Kind::Dir | Kind::LinkedDir) {
                        glob(path, rest, out, errors);
                    }
                }
            }
            Err(e) => push_read_error(errors, readable(&dir), &e),
        }
    }
}

/// Whether `name` matches `pattern`, where `*` stands for any run of
/// characters and `?` for any one character (case-sensitive). Only the last
/// `*` is ever retried, so this takes at most pattern × name steps, never
/// exponential time.
pub(crate) fn wildcard_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // The last `*` seen, and where in `name` it stopped matching.
    let mut star: Option<(usize, usize)> = None;
    while let Some(&c) = name.get(n) {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(&q) if q == '?' || q == c => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((s, m)) => {
                    star = Some((s, m + 1));
                    p = s + 1;
                    n = m + 1;
                }
                None => return false,
            },
        }
    }
    pattern
        .get(p..)
        .is_some_and(|tail| tail.iter().all(|&c| c == '*'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        for (pattern, name) in [
            ("*.html", "index.html"),
            ("*.html", ".html"),
            ("*", ""),
            ("*", "x"),
            ("a?c", "abc"),
            ("a*b*c", "aXbYbZc"),
            ("*a*", "banana"),
            ("**", "x.htm"),
            ("p?st-*.htm*", "post-1.html"),
            ("é*", "école"),
            ("?", "é"),
        ] {
            assert!(wildcard_match(pattern, name), "{pattern} {name}");
        }
        for (pattern, name) in [
            ("*.html", "index.htm"),
            ("*.html", "index.html.bak"),
            ("a?c", "ac"),
            ("a*b*c", "aXbY"),
            ("?", ""),
            ("x", "X"),
            ("", "x"),
        ] {
            assert!(!wildcard_match(pattern, name), "{pattern} {name}");
        }
        // Linear, not exponential, on a pathological pattern.
        let name = "a".repeat(10_000);
        assert!(!wildcard_match(&("*a".repeat(50) + "b"), &name));
        assert!(wildcard_match(&("*a".repeat(50) + "*"), &name));
    }

    #[test]
    fn patterns_split_at_the_first_wildcard() {
        assert_eq!(split_pattern("*.html"), ("", vec!["*.html"]));
        assert_eq!(
            split_pattern("public/**/**/*.html"),
            ("public/", vec!["**", "*.html"])
        );
        assert_eq!(
            split_pattern("/srv/site/p?ges/index.html"),
            ("/srv/site/", vec!["p?ges", "index.html"])
        );
        assert_eq!(split_pattern("a//b*/"), ("a//", vec!["b*"]));
        assert_eq!(split_pattern("é/ü*"), ("é/", vec!["ü*"]));
    }

    /// A fresh directory tree for one test.
    fn tree(test: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("domq-files-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(&path, "<p>x</p>").expect("write");
        }
        root
    }

    fn relative(root: &Path, expanded: &Expanded) -> Vec<String> {
        let root = root.to_str().expect("utf-8");
        expanded
            .files
            .iter()
            .map(|f| {
                f.strip_prefix(root)
                    .unwrap_or(f)
                    .trim_start_matches(is_separator)
                    .replace('\\', "/")
            })
            .collect()
    }

    #[test]
    fn directories_and_globs() {
        let root = tree(
            "walk",
            &[
                "b.html",
                "a.HTM",
                "notes.txt",
                "sub/z.html",
                "sub/deeper/y.htm",
                "sub/style.css",
                ".hidden/x.html",
                "sub/.cache/w.html",
                "sub.html/inner.html",
            ],
        );
        let dir = root.to_str().expect("utf-8");
        let walked = expand(dir);
        assert!(walked.errors.is_empty(), "{:?}", walked.errors);
        let all = [
            "a.HTM",
            "b.html",
            "sub/deeper/y.htm",
            "sub/z.html",
            "sub.html/inner.html",
        ];
        assert_eq!(relative(&root, &walked), all);
        assert_eq!(relative(&root, &expand(&format!("{dir}/"))), all);
        // `**` is any number of directories, none included.
        let html = expand(&format!("{dir}/**/*.html"));
        assert_eq!(
            relative(&root, &html),
            ["b.html", "sub/z.html", "sub.html/inner.html"]
        );
        // What a pattern matches is checked whatever its extension.
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/**/*"))),
            [
                "a.HTM",
                "b.html",
                "notes.txt",
                "sub/deeper/y.htm",
                "sub/style.css",
                "sub/z.html",
                "sub.html/inner.html"
            ]
        );
        // A matched directory is walked; a matched file is taken as it is.
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/s*"))),
            ["sub/deeper/y.htm", "sub/z.html", "sub.html/inner.html"]
        );
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/*.txt"))),
            ["notes.txt"]
        );
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/*/z.html"))),
            ["sub/z.html"]
        );
        // Hidden names only match a pattern that starts with a dot.
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/.*/*.html"))),
            [".hidden/x.html"]
        );
        // Nothing matches: an error, no files.
        let none = expand(&format!("{dir}/*.xml"));
        assert!(none.files.is_empty());
        assert_eq!(none.errors.len(), 1);
        assert!(none.errors[0].starts_with("no files match"), "{none:?}");
        // A literal path, missing or not, is left for reading to report.
        let literal = format!("{dir}/missing.html");
        assert_eq!(expand(&literal).files, [literal]);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn empty_directories_are_an_error() {
        let root = tree("empty", &["only.txt"]);
        let expanded = expand(root.to_str().expect("utf-8"));
        assert!(expanded.files.is_empty());
        assert!(
            expanded.errors[0].starts_with("no .html or .htm files in"),
            "{expanded:?}"
        );
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn link_loops_are_not_followed() {
        let root = tree("loop", &["a/x.html"]);
        std::os::unix::fs::symlink(&root, root.join("a/back")).expect("symlink");
        std::os::unix::fs::symlink(root.join("a/x.html"), root.join("y.html")).expect("symlink");
        let dir = root.to_str().expect("utf-8");
        assert_eq!(relative(&root, &expand(dir)), ["a/x.html", "y.html"]);
        assert_eq!(
            relative(&root, &expand(&format!("{dir}/**/*.html"))),
            ["a/x.html", "y.html"]
        );
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_glob_dirs_report_errors() {
        use std::os::unix::fs::PermissionsExt;

        let root = tree("unreadable", &["ok.html", "private/secret.html"]);
        let priv_dir = root.join("private");
        fs::set_permissions(&priv_dir, fs::Permissions::from_mode(0o000)).expect("chmod");
        let is_unreadable = fs::read_dir(&priv_dir).is_err();
        if is_unreadable {
            let dir = root.to_str().expect("utf-8");
            let expanded = expand(&format!("{dir}/**/*.html"));
            assert_eq!(relative(&root, &expanded), ["ok.html"]);
            assert!(
                !expanded.errors.is_empty(),
                "expected read error for unreadable subtree: {expanded:?}"
            );
        }
        let _ = fs::set_permissions(&priv_dir, fs::Permissions::from_mode(0o755));
        fs::remove_dir_all(&root).ok();
    }
}
