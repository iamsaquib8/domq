//! `domq mcp --allow-read DIR`: reading a page from a file, only under the
//! directories the server was started with.
//!
//! A `path` is refused when it has a `..` component, when it does not
//! resolve — symlinks followed — to a regular file inside an allowed
//! directory (compared component by component after both are
//! canonicalized), or when the file is larger than `--max-input-bytes`.
//! The bytes are decoded as the CLI decodes a file: BOM, then
//! `<meta charset>`, then UTF-8, falling back to Windows-1252.
//!
//! The check and the read are two steps: someone who can write to an
//! allowed directory while the server runs could swap a checked file for a
//! symlink in between. Allow directories that only you (and the tool that
//! saves pages there) write to.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// `dir` canonicalized, for `--allow-read`: it must exist and be a directory.
pub fn allowed_dir(dir: &str) -> Result<PathBuf, String> {
    let canonical =
        fs::canonicalize(dir).map_err(|e| format!("--allow-read '{dir}': {}", reason(&e)))?;
    if !canonical.is_dir() {
        return Err(format!("--allow-read '{dir}': not a directory"));
    }
    Ok(canonical)
}

/// The text of the file at `path` (relative to an allowed directory, tried
/// in order, or absolute inside one), at most `max_bytes` long.
pub fn read(allowed: &[PathBuf], path: &str, max_bytes: usize) -> Result<String, String> {
    if allowed.is_empty() {
        return Err(
            "reading files is off on this server: pass the page as `html` (the \
                    server takes `path` when started with domq mcp --allow-read DIR)"
                .to_string(),
        );
    }
    let file = resolve(allowed, path)?;
    let size = fs::metadata(&file)
        .map_err(|e| format!("cannot read `{path}`: {}", reason(&e)))?
        .len();
    let too_large = |size: u64| {
        format!(
            "`{path}` is {size} bytes, over this server's limit of {max_bytes} bytes (domq mcp \
             --max-input-bytes)"
        )
    };
    if size > max_bytes as u64 {
        return Err(too_large(size));
    }
    // Read one byte past the limit, in case the file grew since.
    let mut bytes = Vec::new();
    File::open(&file)
        .and_then(|f| f.take(max_bytes as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("cannot read `{path}`: {}", reason(&e)))?;
    if bytes.len() > max_bytes {
        return Err(too_large(bytes.len() as u64));
    }
    Ok(domq::decode(&bytes).text)
}

/// The canonical path of the regular file `path` names inside an allowed
/// directory.
fn resolve(allowed: &[PathBuf], path: &str) -> Result<PathBuf, String> {
    let given = Path::new(path);
    if path.trim().is_empty() {
        return Err("`path` is empty".to_string());
    }
    if given.components().any(|c| c == Component::ParentDir) {
        return Err(format!("`{path}`: '..' is not allowed in `path`"));
    }
    let candidates: Vec<PathBuf> = if given.is_absolute() {
        vec![given.to_path_buf()]
    } else {
        allowed.iter().map(|dir| dir.join(given)).collect()
    };
    let mut found_outside = false;
    for candidate in candidates {
        let canonical = match fs::canonicalize(&candidate) {
            Ok(canonical) => canonical,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("cannot read `{path}`: {}", reason(&e))),
        };
        if !allowed.iter().any(|dir| canonical.starts_with(dir)) {
            // A symlink out, or an absolute path elsewhere.
            found_outside = true;
            continue;
        }
        if !canonical.is_file() {
            return Err(format!("`{path}` is not a regular file"));
        }
        return Ok(canonical);
    }
    if found_outside {
        return Err(format!(
            "`{path}` is outside the directories this server may read (domq mcp --allow-read)"
        ));
    }
    Err(format!(
        "no such file: `{path}` (paths are relative to {})",
        allowed
            .iter()
            .map(|d| format!("'{}'", d.display()))
            .collect::<Vec<_>>()
            .join(" or ")
    ))
}

/// An I/O error's reason, without the "(os error 2)" suffix.
fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "no such file or directory".to_string(),
        io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory with `page.html`, `sub/inner.html` and a file next
    /// to it, outside.
    fn fixture(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("domq-sandbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("allowed");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("page.html"), "<p>page</p>").unwrap();
        fs::write(dir.join("sub/inner.html"), "<p>inner</p>").unwrap();
        fs::write(root.join("secret.html"), "<p>secret</p>").unwrap();
        (root, allowed_dir(dir.to_str().unwrap()).unwrap())
    }

    #[test]
    fn reads_files_inside_and_nothing_else() {
        let (root, dir) = fixture("read");
        let allowed = [dir.clone()];
        let read = |path: &str| read(&allowed, path, 1000);
        assert_eq!(read("page.html").as_deref(), Ok("<p>page</p>"));
        assert_eq!(read("sub/inner.html").as_deref(), Ok("<p>inner</p>"));
        assert_eq!(read("./sub/inner.html").as_deref(), Ok("<p>inner</p>"));
        let absolute = dir.join("page.html");
        assert_eq!(
            read(absolute.to_str().unwrap()).as_deref(),
            Ok("<p>page</p>")
        );

        for (path, message) in [
            ("../secret.html", "'..' is not allowed"),
            ("sub/../../secret.html", "'..' is not allowed"),
            ("sub/../page.html", "'..' is not allowed"),
            ("missing.html", "no such file: `missing.html`"),
            ("sub", "is not a regular file"),
            ("", "`path` is empty"),
        ] {
            let err = read(path).unwrap_err();
            assert!(err.contains(message), "{path}: {err}");
        }
        let outside = root.join("secret.html");
        let err = read(outside.to_str().unwrap()).unwrap_err();
        assert!(err.contains("outside the directories"), "{err}");

        let err = super::read(&allowed, "page.html", 5).unwrap_err();
        assert!(
            err.contains("11 bytes, over this server's limit of 5"),
            "{err}"
        );
        let err = super::read(&[], "page.html", 1000).unwrap_err();
        assert!(err.contains("reading files is off"), "{err}");
        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_are_refused() {
        use std::os::unix::fs::symlink;
        let (root, dir) = fixture("symlinks");
        symlink(root.join("secret.html"), dir.join("escape.html")).unwrap();
        symlink(&root, dir.join("up")).unwrap();
        symlink("/etc/hosts", dir.join("hosts")).unwrap();
        symlink(dir.join("page.html"), dir.join("alias.html")).unwrap();
        let allowed = [dir.clone()];
        for path in ["escape.html", "up/secret.html", "hosts"] {
            let err = read(&allowed, path, 1 << 20).unwrap_err();
            assert!(err.contains("outside the directories"), "{path}: {err}");
        }
        // A symlink that stays inside is fine.
        assert_eq!(
            read(&allowed, "alias.html", 1000).as_deref(),
            Ok("<p>page</p>")
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn several_directories_and_encodings() {
        let (root, dir) = fixture("several");
        let other = root.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("latin1.html"), b"<p>caf\xe9</p>").unwrap();
        let other = allowed_dir(other.to_str().unwrap()).unwrap();
        let allowed = [dir, other];
        assert_eq!(
            read(&allowed, "latin1.html", 1000).as_deref(),
            Ok("<p>café</p>")
        );
        assert_eq!(
            read(&allowed, "page.html", 1000).as_deref(),
            Ok("<p>page</p>")
        );
        let err = allowed_dir(root.join("nope").to_str().unwrap()).unwrap_err();
        assert!(err.contains("no such file or directory"), "{err}");
        let err = allowed_dir(root.join("secret.html").to_str().unwrap()).unwrap_err();
        assert!(err.contains("not a directory"), "{err}");
        fs::remove_dir_all(&root).ok();
    }
}
