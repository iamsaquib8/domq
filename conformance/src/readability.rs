//! Shared scoring and Markdown rendering for Mozilla Readability's test pages.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Load and score all Readability pages under `here/readability/test/test-pages`.
pub fn load_and_score(here: &Path) -> Result<(Vec<Page>, String), String> {
    let dir = here.join("readability/test/test-pages");
    let commit = fs::read_to_string(here.join("READABILITY_COMMIT"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let mut pages: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("reading {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("source.html").is_file() && p.join("expected.html").is_file())
        .collect();
    pages.sort();
    let scores: Vec<Page> = pages.iter().filter_map(|p| score(p)).collect();
    Ok((scores, commit))
}

/// Render the `## Agreement with Readability` Markdown section.
#[allow(dead_code)]
pub fn agreement_section(scores: &[Page], commit: &str) -> String {
    let short = commit.get(..7).unwrap_or(commit);
    let n = scores.len();
    let count = |f: &dyn Fn(&Page) -> bool| scores.iter().filter(|p| f(p)).count();
    let mut out = String::new();
    let _ = write!(
        out,
        "## Agreement with Readability

Unlike the human-labelled AEB and WCXB benchmarks above, this section measures
**agreement** with [Mozilla Readability](https://github.com/mozilla/readability)
(Firefox's reader view) on Readability's {n} test pages at commit
[`{short}`](https://github.com/mozilla/readability/tree/{commit}/test/test-pages).
It is not a ground-truth quality score and is not comparable with other
extractors' benchmark numbers.

### Main content

Words of domq's pick against the words of Readability's article, both as
`to_text`, compared as bags of lower-cased words. **Precision**: how much of
what domq kept is article; **recall**: how much of the article domq kept.
Means over the pages.

| Extraction | Precision | Recall | F1 |
|---|---:|---:|---:|
| `main_content()` | {mp} | {mr} | {mf} |
| Whole page (no reader mode) | {wp} | {wr} | {wf} |

| Pages where reader mode's F1 is… | Pages |
|---|---:|
| at least 90% | {f90} |
| 50–90% | {f50} |
| below 50% | {f0} |

On {fallback} pages `main_content()` found no container and the whole page
was used.

### Metadata

`Dom::metadata()` and `Dom::article()` against Readability's metadata, on
the pages where Readability found a value; equal after collapsing
whitespace.

| Field | Pages | `metadata()` | Same | `article()` | Same |
|---|---:|---|---:|---|---:|
",
        mp = pct(mean(scores, |p| p.main.precision)),
        mr = pct(mean(scores, |p| p.main.recall)),
        mf = pct(mean(scores, |p| p.main.f1)),
        wp = pct(mean(scores, |p| p.whole.precision)),
        wr = pct(mean(scores, |p| p.whole.recall)),
        wf = pct(mean(scores, |p| p.whole.f1)),
        f90 = count(&|p| p.main.f1 >= 0.9),
        f50 = count(&|p| p.main.f1 >= 0.5 && p.main.f1 < 0.9),
        f0 = count(&|p| p.main.f1 < 0.5),
        fallback = count(&|p| p.fallback),
    );
    for (i, (_, label, meta_field, article_field)) in FIELDS.iter().enumerate() {
        let known: Vec<(bool, Option<bool>)> = scores.iter().filter_map(|p| p.fields[i]).collect();
        let rate = |same: Option<usize>| match same {
            Some(same) if !known.is_empty() => pct(same as f64 / known.len() as f64),
            _ => "—".to_string(),
        };
        let meta_same = known.iter().filter(|s| s.0).count();
        let article_same = known
            .iter()
            .map(|s| s.1.map(usize::from))
            .sum::<Option<usize>>();
        let _ = writeln!(
            out,
            "| {label} | {} | {meta_field} | {} | {article_field} | {} |",
            known.len(),
            rate(Some(meta_same)),
            rate(article_same),
        );
    }
    let judged: Vec<(bool, bool)> = scores.iter().filter_map(|p| p.readable).collect();
    let agree = judged.iter().filter(|(t, o)| t == o).count();
    let yes = judged.iter().filter(|(t, _)| *t).count();
    let yes_too = judged.iter().filter(|(t, o)| *t && *o).count();
    let no_too = judged.iter().filter(|(t, o)| !*t && !*o).count();
    let _ = write!(
        out,
        "
`Article::is_probably_readable()` (a confidence of at least 0.5) agrees with
Readability's `isProbablyReaderable` on {agree} of {} pages: {yes_too} of the
{yes} it calls readable, and {no_too} of the {} it does not.
",
        judged.len(),
        judged.len() - yes,
    );
    let blocks: usize = scores.iter().map(|p| p.json_ld.0).sum();
    let parsed: usize = scores.iter().map(|p| p.json_ld.1).sum();
    let with = count(&|p| p.json_ld.0 > 0);
    let _ = write!(
        out,
        "
`Metadata::json_ld` holds the page's JSON-LD blocks for a JSON parser: on {with} pages, {blocks} blocks, of which {parsed} parse with `serde_json` as returned.
"
    );
    out.push_str(
        "
`metadata()` reads the title, author and published time from the page's
JSON-LD article first (`headline`, `author`, `datePublished`), then from meta
tags and other markup. `article()` builds on it as Readability does: its
title prefers `og:title` to the `<title>` and drops a trailing site name
(\"Article | Site\"), its byline also comes from the page (a `byline` element,
\"By Jane Doe\"), and its excerpt falls back to the first paragraph. Where the
two disagree on convention (domq drops a leading \"By\" and a site name that
Readability keeps in an `og:title`), the rows count that as a difference.

### Hardest pages

The 15 pages with the lowest reader-mode F1, for tuning the heuristic:

| Page | Precision | Recall | F1 |
|---|---:|---:|---:|
",
    );
    let mut worst: Vec<&Page> = scores.iter().collect();
    worst.sort_by(|a, b| a.main.f1.total_cmp(&b.main.f1).then(a.name.cmp(&b.name)));
    for page in worst.iter().take(15) {
        let _ = writeln!(
            out,
            "| `{}`{} | {} | {} | {} |",
            page.name,
            if page.fallback { " (whole page)" } else { "" },
            pct(page.main.precision),
            pct(page.main.recall),
            pct(page.main.f1)
        );
    }
    out.push_str(
        "
The test pages are © their publishers, collected by the Readability project
(Apache-2.0); they are downloaded by `conformance/fetch.sh`, not stored in
this repository.
",
    );
    out
}

/// Precision, recall and F1 of one extraction.
#[derive(Clone, Copy, Default)]
pub struct Prf {
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
}

/// The metadata fields compared, as (Readability's key, label, `metadata()`
/// field, `article()` field).
const FIELDS: &[(&str, &str, &str, &str)] = &[
    ("title", "title", "`title`", "`title`"),
    ("byline", "author (byline)", "`author`", "`byline`"),
    ("siteName", "site name", "`site_name`", "—"),
    ("lang", "language", "`lang`", "`lang`"),
    (
        "publishedTime",
        "published time",
        "`published`",
        "`published`",
    ),
    ("excerpt", "excerpt", "`description`", "`excerpt`"),
];

#[allow(dead_code)]
pub struct Page {
    name: String,
    main: Prf,
    whole: Prf,
    /// `main_content()` returned `None`.
    fallback: bool,
    /// Per [`FIELDS`] entry: `None` when Readability found no value, else
    /// whether `metadata()`'s value matches, and `article()`'s (`None` for
    /// a field it does not have).
    fields: Vec<Option<(bool, Option<bool>)>>,
    /// `metadata().json_ld`: how many blocks, and how many parse as JSON.
    json_ld: (usize, usize),
    /// Readability's `readerable` and `article().is_probably_readable()`.
    readable: Option<(bool, bool)>,
}

fn score(dir: &Path) -> Option<Page> {
    let source = fs::read_to_string(dir.join("source.html")).ok()?;
    let expected = fs::read_to_string(dir.join("expected.html")).ok()?;
    let reference = words(&domq::parse(&expected).to_text());
    let dom = domq::parse(&source);
    let whole_text = dom.to_text();
    let (main_text, fallback) = match dom.main_content() {
        Some(main) => (main.to_text(), false),
        None => (whole_text.clone(), true),
    };
    let metadata: serde_json::Value = fs::read_to_string(dir.join("expected-metadata.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let m = dom.metadata();
    let article = dom.article();
    let ours = |key: &str| -> Option<String> {
        match key {
            "title" => m.title.clone(),
            "byline" => m.author.clone(),
            "siteName" => m.site_name.clone(),
            "lang" => m.lang.clone(),
            "publishedTime" => m.published.clone(),
            "excerpt" => m.description.clone(),
            _ => None,
        }
    };
    // `None`: `article()` has no such field; `Some(None)`: no value.
    let article_field = |key: &str| -> Option<Option<String>> {
        let a = article.as_ref();
        Some(match key {
            "title" => a.and_then(|a| a.title.clone()),
            "byline" => a.and_then(|a| a.byline.clone()),
            "lang" => a.and_then(|a| a.lang.clone()),
            "publishedTime" => a.and_then(|a| a.published.clone()),
            "excerpt" => a.and_then(|a| a.excerpt.clone()),
            _ => return None,
        })
    };
    let fields = FIELDS
        .iter()
        .map(|(key, ..)| {
            let theirs = metadata.get(key)?.as_str().map(normalize)?;
            if theirs.is_empty() {
                return None;
            }
            let same =
                |value: Option<String>| value.map(|v| normalize(&v)).as_ref() == Some(&theirs);
            Some((same(ours(key)), article_field(key).map(same)))
        })
        .collect();
    let readable = metadata
        .get("readerable")
        .and_then(serde_json::Value::as_bool)
        .map(|theirs| {
            let ours = article.as_ref().is_some_and(|a| a.is_probably_readable());
            (theirs, ours)
        });
    let parsed = m
        .json_ld
        .iter()
        .filter(|b| serde_json::from_str::<serde_json::Value>(b).is_ok())
        .count();
    Some(Page {
        name: dir.file_name()?.to_str()?.to_string(),
        main: prf(&words(&main_text), &reference),
        whole: prf(&words(&whole_text), &reference),
        fallback,
        fields,
        json_ld: (m.json_ld.len(), parsed),
        readable,
    })
}

fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The bag of lower-cased words (runs of letters and digits) in `text`.
pub fn words(text: &str) -> HashMap<String, usize> {
    let mut bag = HashMap::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if !word.is_empty() {
            *bag.entry(word.to_lowercase()).or_insert(0) += 1;
        }
    }
    bag
}

pub fn prf(got: &HashMap<String, usize>, want: &HashMap<String, usize>) -> Prf {
    let total = |bag: &HashMap<String, usize>| bag.values().sum::<usize>();
    let common: usize = got
        .iter()
        .map(|(w, n)| (*n).min(want.get(w).copied().unwrap_or(0)))
        .sum();
    let (g, w) = (total(got), total(want));
    let precision = if g == 0 {
        0.0
    } else {
        common as f64 / g as f64
    };
    let recall = if w == 0 {
        1.0
    } else {
        common as f64 / w as f64
    };
    let f1 = if precision + recall == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    };
    Prf {
        precision,
        recall,
        f1,
    }
}

fn mean(scores: &[Page], pick: impl Fn(&Page) -> f64) -> f64 {
    if scores.is_empty() {
        return 0.0;
    }
    scores.iter().map(pick).sum::<f64>() / scores.len() as f64
}

pub fn pct(x: f64) -> String {
    format!("{:.1}%", x * 100.0)
}

#[allow(dead_code)]
pub fn summary(scores: &[Page]) -> String {
    format!(
        "{} pages\nreader mode: precision {} recall {} F1 {}\nwhole page:  precision {} recall {} F1 {}\n",
        scores.len(),
        pct(mean(scores, |p| p.main.precision)),
        pct(mean(scores, |p| p.main.recall)),
        pct(mean(scores, |p| p.main.f1)),
        pct(mean(scores, |p| p.whole.precision)),
        pct(mean(scores, |p| p.whole.recall)),
        pct(mean(scores, |p| p.whole.f1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_bags_of_words() {
        let s = prf(&words("The cat, the hat."), &words("the cat sat"));
        assert!(
            (s.precision - 0.5).abs() < 1e-9,
            "2 of 4 words kept are article"
        );
        assert!((s.recall - 2.0 / 3.0).abs() < 1e-9);
        let perfect = prf(&words("A b"), &words("a B"));
        assert!((perfect.f1 - 1.0).abs() < 1e-9);
        assert_eq!(prf(&words(""), &words("x")).f1, 0.0);
    }
}
