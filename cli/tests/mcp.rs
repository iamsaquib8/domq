//! `domq mcp` end to end: the real binary, its options and its limits.

use std::io::Write;
use std::process::{Command, Stdio};

/// Run `domq mcp ARGS` with `stdin`; its stdout lines, stderr and exit code.
fn mcp(args: &[&str], stdin: &[u8]) -> (Vec<String>, String, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .arg("mcp")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn domq");
    if let Err(e) = child.stdin.take().expect("stdin").write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "write stdin: {e}");
    }
    let out = child.wait_with_output().expect("wait");
    (
        String::from_utf8(out.stdout)
            .expect("utf8")
            .lines()
            .map(String::from)
            .collect(),
        String::from_utf8(out.stderr).expect("utf8"),
        out.status.code().unwrap_or(-1),
    )
}

/// A JSON string literal.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A legacy `tools/call` request line (no `_meta` needed).
fn call(id: u32, tool: &str, arguments: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#
    ) + "\n"
}

#[test]
fn limits_from_the_command_line() {
    let page = format!("<p>{}</p>", "word ".repeat(400));
    let html = format!(r#"{{"html":{}}}"#, json(&page));
    let input = [
        call(1, "text", &html),
        call(2, "text", r#"{"html":"<p>ok</p>"}"#),
    ]
    .concat();
    let (lines, err, code) = mcp(&["--max-input-bytes", "1K"], input.as_bytes());
    assert_eq!(code, 0, "{err}");
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].contains("over this server's limit of 1024 bytes")
            && lines[0].contains(r#""isError":true"#),
        "{}",
        lines[0]
    );
    assert!(lines[1].contains(r#""text":"ok""#), "{}", lines[1]);

    let (lines, _, _) = mcp(&["--max-output-bytes=1000"], input.as_bytes());
    assert!(
        lines[0].contains("--max-output-bytes") && lines[0].contains(r#""isError":true"#),
        "{}",
        lines[0]
    );

    let (lines, _, _) = mcp(&["--max-depth", "0"], call(3, "text", &html).as_bytes());
    assert!(
        lines[0].contains(r#""input_truncated":true"#),
        "{}",
        lines[0]
    );
}

#[test]
fn a_message_over_the_limit_is_refused_and_the_next_one_served() {
    // --max-input-bytes 0 leaves room for 1 MiB of message.
    let huge = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"text","arguments":{{"html":"{}"}}}}}}"#,
        "x".repeat((1 << 20) + 10)
    ) + "\n";
    let input = huge + &call(2, "text", r#"{"html":""}"#);
    let (lines, err, code) = mcp(&["--max-input-bytes", "0"], input.as_bytes());
    assert_eq!(code, 0, "{err}");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600"#)
            && lines[0].contains("larger than this server's limit of 1048576 bytes"),
        "{}",
        lines[0]
    );
    assert!(lines[1].contains(r#""id":2"#), "{}", lines[1]);
}

#[test]
fn bad_options_are_usage_errors() {
    for (args, message) in [
        (
            &["--max-input-bytes", "lots"][..],
            "--max-input-bytes takes a size in bytes",
        ),
        (&["--max-nodes"], "option '--max-nodes' needs a value"),
        (&["--max-dpeth", "3"], "did you mean '--max-depth'?"),
        (&["page.html"], "domq mcp takes options only"),
    ] {
        let (lines, err, code) = mcp(args, b"");
        assert_eq!(code, 2, "{args:?}");
        assert!(lines.is_empty());
        assert!(
            err.contains(message) && err.contains("domq mcp --help"),
            "{args:?}: {err}"
        );
    }
}

/// A fresh directory for one test.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("domq-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[test]
fn allow_read_serves_files_under_the_directory_only() {
    let root = scratch("allow-read");
    let cache = root.join("cache");
    std::fs::create_dir_all(cache.join("site")).expect("mkdir");
    std::fs::write(
        cache.join("site/post.html"),
        "<nav><a href=/>Home</a></nav><article><h1>Post</h1><p>Body.</p></article>",
    )
    .expect("write");
    std::fs::write(root.join("secret.html"), "<p>secret</p>").expect("write");
    std::fs::write(cache.join("big.html"), "x".repeat(5000)).expect("write");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("secret.html"), cache.join("link.html"))
            .expect("symlink");
        std::os::unix::fs::symlink("/etc", cache.join("etc")).expect("symlink");
    }
    let cache_arg = cache.to_str().expect("utf8 path");
    let absolute = cache.join("site/post.html");
    let outside = root.join("secret.html");
    let args = |path: &str| format!(r#"{{"path":{}}}"#, json(path));
    let input = [
        call(
            1,
            "markdown",
            r#"{"path":"site/post.html","selector":"article"}"#,
        ),
        call(2, "select", r#"{"path":"site/post.html","selector":"h1"}"#),
        call(3, "text", &args(absolute.to_str().expect("utf8"))),
        call(4, "text", &args("../secret.html")),
        call(5, "text", &args(outside.to_str().expect("utf8"))),
        call(6, "text", &args("missing.html")),
        call(7, "text", r#"{"path":"site/post.html","html":"<p>x</p>"}"#),
        call(8, "text", &args("big.html")),
        call(9, "text", &args("site")),
        call(10, "text", &args("link.html")),
        call(11, "text", &args("etc/hosts")),
    ]
    .concat();
    let (lines, err, code) = mcp(
        &["--allow-read", cache_arg, "--max-input-bytes", "4K"],
        input.as_bytes(),
    );
    assert_eq!(code, 0, "{err}");
    assert_eq!(lines.len(), 11, "{lines:?}");
    let ok = |i: usize, expected: &str| {
        assert!(
            lines[i].contains(expected) && lines[i].contains(r#""isError":false"#),
            "{i}: {}",
            lines[i]
        );
    };
    let refused = |i: usize, expected: &str| {
        assert!(
            lines[i].contains(expected) && lines[i].contains(r#""isError":true"#),
            "{i}: {}",
            lines[i]
        );
    };
    ok(0, r##""text":"# Post\n\nBody.""##);
    ok(1, r#""text":"Post""#);
    ok(2, "Home");
    refused(3, "'..' is not allowed");
    refused(4, "outside the directories this server may read");
    refused(5, "no such file: `missing.html`");
    refused(6, "give `html` or `path`, not both");
    refused(7, "over this server's limit of 4096 bytes");
    refused(8, "is not a regular file");
    if cfg!(unix) {
        refused(9, "outside the directories this server may read");
        refused(10, "outside the directories this server may read");
    }
    assert!(!lines.iter().any(|l| l.contains("<p>secret</p>")));

    // Off by default: `path` is refused with a pointer to the option.
    let (lines, _, _) = mcp(&[], call(1, "text", &args("site/post.html")).as_bytes());
    assert!(
        lines[0].contains("reading files is off") && lines[0].contains("--allow-read"),
        "{}",
        lines[0]
    );
    let (lines, _, _) = mcp(&[], call(1, "text", "{}").as_bytes());
    assert!(
        lines[0].contains("missing required argument `html`"),
        "{}",
        lines[0]
    );
    // The directory must exist.
    let missing = root.join("nope");
    let (_, err, code) = mcp(&["--allow-read", missing.to_str().expect("utf8")], b"");
    assert_eq!(code, 2);
    assert!(
        err.contains("--allow-read") && err.contains("no such file or directory"),
        "{err}"
    );
    std::fs::remove_dir_all(&root).ok();
}
