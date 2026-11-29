Reader mode in one call: `Dom::article()` returns an `Article` with the main
content node, a 0–1 `confidence` that it is an article and the `reasons`
behind it (`is_probably_readable()` for a confidence of at least 0.5), and the
article's title (the site name taken off), byline (also from a "By …" line),
publication date, excerpt, language, word count and reading time, with the
page's `Metadata`. The confidence is a documented heuristic over what
`main_content()` measures; on WCXB it ranks good extractions above bad ones
with an AUC of 0.86 (dev) and 0.90 (test), and `docs/reader-mode.md` measures
the fields against Readability. CLI: `--article` prints the article as JSON
with its content as Markdown, and `--min-confidence SCORE` makes `--main` and
`--article` exit 1 on a doubtful page
([#195](https://github.com/iamsaquib8/domq/issues/195)).
