//! Score domq's reader mode against Mozilla Readability's test pages.
//!
//! The combined report (`docs/reader-mode.md`, labelled AEB/WCXB benchmarks
//! first followed by agreement with Readability) is written and checked by
//! `--bin quality`. This binary remains for printing Readability's summary and
//! debugging single pages with `--explain PAGE`.
//!
//! ```text
//! sh conformance/fetch.sh
//! cargo run --release --manifest-path conformance/Cargo.toml --bin reader
//! cargo run --release --manifest-path conformance/Cargo.toml --bin reader -- --explain engadget
//! ```

#[path = "../readability.rs"]
mod readability;

use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::{env, fs};

fn main() -> ExitCode {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = here.join("readability/test/test-pages");
    let mut explain = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--explain" => explain = args.next(),
            "-h" | "--help" => {
                println!("usage: reader [--explain PAGE]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!(
                    "reader: unknown argument '{other}' (use `--bin quality --write/--check docs/reader-mode.md` for the report)"
                );
                return ExitCode::from(2);
            }
        }
    }
    if let Some(page) = explain {
        return explain_page(&dir.join(page));
    }
    let (scores, _commit) = match readability::load_and_score(here) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("reader: {e}\nRun `sh conformance/fetch.sh` first.");
            return ExitCode::from(2);
        }
    };
    print!("{}", readability::summary(&scores));
    ExitCode::SUCCESS
}

/// `--explain`: which element `main_content()` picked on one page, its
/// ancestors, and the words it missed or added most.
fn explain_page(dir: &Path) -> ExitCode {
    let (Ok(source), Ok(expected)) = (
        fs::read_to_string(dir.join("source.html")),
        fs::read_to_string(dir.join("expected.html")),
    ) else {
        eprintln!(
            "reader: no source.html / expected.html in {}",
            dir.display()
        );
        return ExitCode::from(2);
    };
    let dom = domq::parse(&source);
    let reference = readability::words(&domq::parse(&expected).to_text());
    let describe = |n: domq::NodeRef<'_>| {
        let mut s = format!("<{}", n.tag_name().unwrap_or("?"));
        for key in ["id", "class", "role", "itemprop"] {
            if let Some(v) = n.attr(key) {
                let _ = write!(s, " {key}=\"{}\"", v.chars().take(60).collect::<String>());
            }
        }
        let words: usize = readability::words(&n.to_text()).values().sum();
        format!("{s}> ({words} words)")
    };
    let Some(main) = dom.main_content() else {
        println!("main_content(): None (the whole page is used)");
        return ExitCode::SUCCESS;
    };
    println!("picked: {}", describe(main));
    for (depth, a) in main.ancestors().enumerate().take(6) {
        println!("  {}parent: {}", "  ".repeat(depth), describe(a));
    }
    let got = readability::words(&main.to_text());
    let s = readability::prf(&got, &reference);
    println!(
        "precision {} recall {} F1 {}",
        readability::pct(s.precision),
        readability::pct(s.recall),
        readability::pct(s.f1)
    );
    let mut missing: Vec<(&String, usize)> = reference
        .iter()
        .map(|(w, n)| (w, n.saturating_sub(got.get(w).copied().unwrap_or(0))))
        .filter(|(_, n)| *n > 0)
        .collect();
    missing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let total_missing: usize = missing.iter().map(|(_, n)| n).sum();
    println!(
        "missed {total_missing} words, e.g. {:?}",
        missing
            .iter()
            .take(12)
            .map(|(w, _)| w.as_str())
            .collect::<Vec<_>>()
    );
    ExitCode::SUCCESS
}
