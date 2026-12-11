# domq — query HTML from your shell

`domq` reads HTML on stdin and prints what your CSS selector matches — as HTML,
attribute values, readable text, **Markdown**, JSON or CSV. It also pulls named
fields out of a page as JSON, **lints** HTML for common accessibility and
markup problems, and runs as an **MCP server** for AI agents. It's a tiny, zero-dependency, never-panicking CLI built on
[`domq`](https://github.com/iamsaquib8/domq), and its flags are
compatible with [`htmlq`](https://github.com/mgdm/htmlq), so it drops into existing
scripts.

```sh
cargo install domq-cli            # from source
cargo binstall domq-cli           # prebuilt binary
brew install iamsaquib8/tap/domq  # Homebrew (macOS / Linux)
```

Prebuilt binaries for Linux (x86_64, arm64), macOS (Intel, Apple Silicon) and
Windows, plus a WASI build (`wasmtime domq.wasm …`), are attached to every
[GitHub release](https://github.com/iamsaquib8/domq/releases).

Homebrew installs shell completions and the man page; elsewhere, `domq
completions bash|zsh|fish|powershell` prints a completion script
(`source <(domq completions bash)`) and `domq man` prints the `domq(1)` man
page as roff (`mkdir -p ~/.local/share/man/man1 && domq man > ~/.local/share/man/man1/domq.1`). Both are made
from the binary's own option table, so they always match its version.

## Examples

```sh
# Every navigation link on a page, as absolute URLs
curl -sL https://www.rust-lang.org | domq -b https://www.rust-lang.org -a href 'nav a'

# Headlines as plain text
curl -s https://news.ycombinator.com | domq -t '.titleline > a'

# An article as Markdown, without the chrome — ready for an LLM prompt
curl -sL https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/ | domq --main --markdown

# Every link on a page, absolute, as url<TAB>text
curl -sL https://www.rust-lang.org | domq -b https://www.rust-lang.org --links

# A table as CSV
domq --csv -1 '#results' < report.html > results.csv

# Count images that are missing alt text
domq -c 'img:not([alt])' < page.html

# Lint pages in CI: file:line:col findings, exit 1 on errors or warnings
domq lint index.html docs/*.html

# What changed between two renders of a page, ignoring formatting
domq diff before.html after.html

# llms.txt and llms-full.txt for a built docs site
domq llms-txt public --base-url https://docs.example.com/

# Pretty-print a messy fragment
echo '<ul><li>a<li>b</ul>' | domq -p

# Third row of every table, as JSON
domq -j 'table tr:nth-child(3)' -f report.html
```

## Options

| flag | what it does |
|---|---|
| `-a, --attribute <NAME>` | print this attribute of each match (no selector = all elements) |
| `-t, --text` | readable text of each match (block elements → line breaks, scripts dropped) |
| `--wrap <N>` | wrap `-t` and `-m` lines at `N` columns, breaking at spaces (`<pre>` text, code, headings and tables are kept; `0` does not wrap) |
| `--align-tables` | lay tables out as aligned columns in `-t` output, instead of tab-separated cells |
| `-m, --markdown` | each match as Markdown (CommonMark + GFM tables) |
| `--markdown-links <STYLE>` | Markdown link style: `inline` (default), `reference` (`[text][1]` plus definitions at the end) or `footer` (a `### Links` list) |
| `--markdown-images <STYLE>` | Markdown image style: `keep` (default), `alt` (the alt text only) or `drop` |
| `--markdown-drop-data-uris` | leave `data:` URIs out of Markdown links and images (their text stays) |
| `--markdown-headings <STYLE>` | Markdown headings: `atx` (`# Title`, default) or `setext` (`Title` over `===` / `---`, levels 1 and 2) |
| `--markdown-bullet <STYLE>` | Markdown list bullet: `dash` (`-`, default), `star` (`*`) or `plus` (`+`) |
| `--markdown-emphasis <STYLE>` | Markdown emphasis: `star` (`*em*`, `**strong**`, default) or `underscore` (`_em_`, `__strong__`) |
| `--markdown-fence <STYLE>` | Markdown code fence: `backtick` (default) or `tilde` (`~~~`) |
| `--markdown-keep <TAGS>` | write these elements as raw HTML in Markdown (comma-separated tag names, repeatable) |
| `--markdown-skip <TAGS>` | leave these elements out of Markdown, with their content (comma-separated tag names, repeatable) |
| `-j, --json` | matches as a JSON array (whole document as JSON with no selector) |
| `--jsonl` | one JSON value per line ([JSON Lines](https://jsonlines.org)): elements, `-a` values, `-e` objects or `--links` |
| `--csv` | matched `<table>`s as RFC 4180 CSV (default selector `table`), separated by a blank line |
| `-c, --count` | number of matches |
| `-p, --pretty` | indent HTML output |
| `-1, --first` | only the first match |
| `-w, --ignore-whitespace` | skip blank results (with `--links`, links without text) |
| `--exit-status` | exit 1 when nothing matches; without it, no matches still exit 0 |
| `-e, --extract <NAME=SPEC>` | add a field to a JSON object (repeatable; see below) |
| `--links` | every link as `url<TAB>text` (JSON objects with `-j`/`--jsonl`) |
| `--region <REGION>` | with `--links`, only the links in one part of the page: `content`, `navigation`, `header`, `footer`, `sidebar`, `pagination` or `other` |
| `--outline` | semantic page outline (landmarks, headings, controls) with selectors |
| `--meta` | page metadata (title, description, canonical, OpenGraph, JSON-LD, …) as JSON |
| `--article` | reader mode's article as one JSON object: title, byline, date, excerpt, language, word count, reading time, a 0–1 `confidence` with its `reasons`, and the main content as Markdown (`null` when there is nothing to read) |
| `--forms` | every form as JSON: action, method, enctype, fields (name, type, label, value, options) and submit buttons, one form per line (an array with `-j`) |
| `--fingerprint` | a 64-bit simhash of the main content's text (16 hex digits) for near-duplicate detection; with a selector, one per match |
| `--chunks` | the page's Markdown (or each match's) in chunks for RAG, one `{context, heading_path, markdown, estimated_tokens}` object per line (an array with `-j`) |
| `--max-chars <N>` | the largest `--chunks` chunk, in characters (default 2000) |
| `-r, --remove-nodes <SEL>` | remove matching nodes first (repeatable) |
| `--main` | keep only the main content (the article, without navigation, sidebars, footer); on a page with nothing to read (only links, say), nothing matches |
| `--min-confidence <SCORE>` | with `--main` or `--article`, exit 1 (and say so on stderr) when reader mode's confidence that the page is an article is below SCORE, 0 to 1 |
| `-b, --base <URL>` | make relative URLs absolute: `href`, `src`, `srcset`, `action`, `ping`, CSS `url()` in `style`, a meta refresh, … (the library's `Dom::rewrite_urls` lists them all) |
| `-B, --detect-base` | use the document's `<base href>` (itself resolved against `-b`) |
| `--strip-tracking` | remove tracking parameters (`utm_*`, `gclid`, `fbclid`, …) from every URL |
| `--encoding <LABEL>` | decode the input as `utf-8`, `utf-16le`, `utf-16be` or `windows-1252` |
| `-f, --filename <FILE>` / `-o, --output <FILE>` | read / write a file instead of stdin / stdout; repeat `-f` for several files (see below) |
| `--no-filename` | with several files, print each one's output as is, without `FILE:` prefixes or `"file"` fields |

Several selector arguments are joined with spaces (`domq ul '>' li`). With no
selector, the whole document is used.

`-t`, `-m`, `-j`, `--jsonl`, `--csv` and `-c` each pick the output format, so
give at most one: combining two is a usage error (exit 2), not "the last one
wins". The modifiers `-1`, `-w` and `-p` can be added to any of them; `-a`
works with the default output, `-t`, `-j`, `--jsonl` and `-c`. `-e` prints JSON (`-j`, the default, or
`--jsonl`); `--links` prints text lines (the default, or `-t`), `-c`, `-j` or
`--jsonl`; `--outline` prints text lines (the default, or `-t`), `-c`, `-j` or
`--jsonl`; `--meta` and `--article` print JSON; `--chunks` and `--forms` print
JSON Lines (the default), `-j` or `-c`; `--fingerprint` prints text lines (the
default, or `-t`), `-c`, `-j` or `--jsonl`. `-e`, `--links`, `--outline`,
`--meta`, `--article`, `--forms`, `--fingerprint` and `--chunks` are one task
each and don't combine with each other or with `-a`.

The document is prepared in this order: decode, parse, `-r` removals, `-b`/`-B`
URL resolution, `--strip-tracking`, `--main`; then the selector runs. `--meta` and
`--article` always describe the whole page, so `--main` does not narrow them.

Exit codes: `0` success (including "no matches" unless `--exit-status` is set),
`1` invalid selector, I/O error or no matches with `--exit-status`, `2` bad
command-line usage. Run on a terminal with nothing piped in and no `-f`, `domq`
prints a hint and exits 2 rather than wait for input (`-f -` reads the terminal).

## Several files

Repeat `-f` to run over several files in one go, as `grep` does:

```console
$ domq -t h1 -f a.html -f b.html
a.html:Welcome
b.html:Pricing
$ domq -c img -f a.html -f b.html
a.html:3
b.html:0
```

Every output line starts with `FILE:` (stdin is `<stdin>`); `--jsonl` adds a
`"file"` field to each object (a value that is not an object, such as an `-a`
string, becomes `{"file": …, "value": …}`); `--json` prints one array of
`{"file": …, "matches": …}`, with what `--json` prints for that file; and
`--csv` adds a first column with the file name. `--no-filename` prints each
file's output as is, one after another (Markdown and CSV with a blank line
between). `-1` keeps the first match of each file, `--exit-status` fails only
when no file matches, and `-o` writes one combined output. A file that cannot
be read is reported on stderr and skipped, and the run exits 1. With one `-f`,
the output is exactly that of the same HTML on stdin.

## Extract structured data

`-e NAME=SPEC` adds `NAME` to a JSON object. `SPEC` is:

| SPEC | value |
|---|---|
| `SELECTOR` | readable text of the first match, or `null` |
| `SELECTOR@ATTR` | `ATTR` of the first match that has it, or `null` (URL attributes resolved with `-b`/`-B`) |
| `SELECTOR[]` / `SELECTOR@ATTR[]` | a JSON array over all matches (`[]` when none) |
| `@ATTR`, empty | the scope element itself (see below) |

```sh
$ domq -e title=h1 -e price=.price -e 'tags=.tag[]' -e img=img@src < product.html
{"title":"Desk lamp","price":"$49","tags":["home","lighting"],"img":"/lamp.jpg"}
```

With a positional `SELECTOR`, it is the **scope**: you get one object per match,
with every `-e` evaluated inside it — a JSON array, or one object per line with
`--jsonl`.

```sh
$ domq '.card' -e name=h2 -e url=a@href -e id=@data-id --jsonl < list.html
{"name":"Ann","url":"/u/ann","id":"1"}
{"name":"Bob","url":null,"id":"2"}
```

Only the **last** `@NAME` and a trailing `[]` are special, so selectors with an
`@` inside an attribute value work as written (`a[href^="mailto:me@x.org"]@href`).
Write `\@` for a literal `@` before a name-like suffix (`.w-1\@sm`) — it is also
the CSS escape, so the selector engine reads it as `@`. `-w` skips blank values;
`-1` keeps only the first scope.

Scopes may nest (`domq div -e …` on nested `<div>`s); each one searches its
own subtree, nested scopes included. Each field's selector runs once over the
whole page, so that stays fast however deep the nesting — except a selector
using `:scope`, whose matches differ per scope and which is run inside each
scope separately. Text values cost as much as the text they read, so the text
of deeply nested elements (`-e t=` on nested scopes) adds up, as with `-t div`.

`--links` prints every `<a href>`/`<area href>` (except `javascript:`) with its
readable text — the visible text, else `aria-label`, an image's `alt`, or
`title`. A selector keeps only the links inside its matches (`domq --links
nav`), and `-w` skips links without text. URLs are resolved like everything
else: as written by default, against `-b URL`, or against the page's `<base
href>` with `-B` (which is itself resolved against `-b`, once).

```sh
$ curl -sL https://www.rust-lang.org | domq -b https://www.rust-lang.org --links nav
https://www.rust-lang.org/	Rust Logo
https://www.rust-lang.org/tools/install	Install
https://www.rust-lang.org/learn	Learn
…
$ curl -sL https://www.rust-lang.org | domq --links --jsonl header
{"url":"/learn/get-started","text":"Get Started"}
{"url":"https://blog.rust-lang.org/releases/latest","text":"Version 1.99.1"}
```

`--region REGION` keeps the links of one part of the page, for a crawler
that wants the content links and the next pages rather than every menu
entry: `content` (the article, posts, results or products, found with
reader mode), `navigation` (menus, breadcrumbs, skip links), `header`,
`footer`, `sidebar` (widgets, filters, related items), `pagination` (`rel=next`
and `rel=prev`, "Next" / "Older posts" links in a dozen languages, pagers) or
`other` (comments links, ads, cookie notices). It is a heuristic over
landmarks, ARIA roles and class names; on the labelled pages in
`tests/pages/links/` it finds every content link, and 97% of what it calls
content is.

```sh
$ domq --links --region pagination -b https://example.com/blog/page/2/ < page.html
https://example.com/blog/	Newer posts
https://example.com/blog/page/3/	Older posts
```

`--meta` prints the page's metadata as one object: `title`, `description`,
`canonical`, `lang`, `site_name`, `image`, `author`, `published`, `keywords`,
`og` and `twitter` (arrays of `[property, value]` pairs, repeats kept),
`json_ld` (blocks as written, minus any CDATA or comment wrapper) and `feeds`. Missing values are `null` or `[]`; with
`-b`/`-B`, `canonical`, `image` and `feeds` are made absolute.

`--article` is reader mode in one object, for pipelines that must know when it
failed: `title` (the site name taken off), `byline`, `published`, `excerpt`,
`lang`, `site_name`, `word_count`, `reading_minutes`, `confidence` (0 to 1, a
heuristic: on WCXB's pages, extractions scoring 0.5 or more are mostly good
and those below mostly not), `readable` (`confidence` of at least 0.5),
`reasons` (how the content was found and what lowered the score, such as
`short` or `links`) and `markdown` (shaped by `--llm` and the `--markdown-*`
flags). `--min-confidence 0.5` makes any `--main` run exit 1 on a doubtful
page, so a crawler can skip it instead of indexing a cookie banner:

```console
$ domq --main -m --min-confidence 0.5 -f page.html > page.md || rm page.md
```

`--forms` prints one JSON object per `<form>`, for filling it in with an HTTP
client or a browser: `action` (resolved like links; a form without one
submits to the page itself, `-b`), `method` (`get`, `post` or `dialog`),
`enctype`, `id`, `name`, `fields` and `submit_buttons`. Each field has `name`,
`type` (`text`, `email`, `checkbox`, `hidden`, …, `select-one`,
`select-multiple`, `textarea`), `label` (from `aria-labelledby`,
`aria-label`, `<label for>`, a wrapping `<label>`, `placeholder` or
`title`), the current `value`, `required`, `disabled` and `readonly`, plus
`checked` for checkboxes and radios and `options` (`value`, `label`,
`selected`, `disabled`) for selects. Fields outside the `<form>` element that
name it in a `form` attribute are included; controls in no form are not. A
selector keeps the forms inside its matches.

```console
$ domq --forms -b https://example.com/account/ < login.html
{"action":"https://example.com/login","method":"post","enctype":"application/x-www-form-urlencoded","id":null,"name":null,"fields":[{"name":"email","type":"email","label":"Email","value":"","required":true,"disabled":false,"readonly":false},{"name":"csrf","type":"hidden","label":null,"value":"t0k3n","required":false,"disabled":false,"readonly":false}],"submit_buttons":[{"name":null,"value":null,"label":"Sign in","action":null,"method":null,"disabled":false}]}
```

`--fingerprint` prints a 64-bit [simhash](https://en.wikipedia.org/wiki/SimHash)
of the page's main content (reader mode, so the menus and footer do not
count) as 16 hex digits. Near duplicates — a print view, a copy with
tracking parameters, the same article on another site — differ in a few bits;
unrelated pages in about half of them. The algorithm (3-word shingles, FNV-1a
and SplitMix64, ASCII case folding only) is fixed, so fingerprints can be
stored and compared across releases ([`domq::simhash`](https://docs.rs/domq/latest/domq/fn.simhash.html)
documents it).

Here `b.html` is the print view of `a.html` (no menu or footer) with one word
added, and `c.html` another article; `a` and `b` differ in one bit:

```console
$ domq --fingerprint -f a.html -f b.html -f c.html
a.html:c862b5ff91af9eab
b.html:c862b5ff91af9ea3
c.html:1b0d81a99ba4cce9
```

## Chunks for RAG

`--chunks` splits the Markdown toward a target of `--max-chars` characters
(2000 by default) for embeddings: at blank lines, never inside a code block
(oversized code blocks still split at line boundaries, and a single line longer
than the target stays intact in its chunk),
with a new section at each heading. Each chunk is a JSON object with the
headings it sits under, so it can be embedded on its own:

```console
$ curl -sL https://example.com/guide | domq --main --chunks --max-chars 1500
{"context":"Guide","heading_path":["Guide"],"markdown":"# Guide\n\nIntro…"}
{"context":"Guide > Install","heading_path":["Guide","Install"],"markdown":"## Install\n\n…"}
```

A SELECTOR chunks each of its matches; `-j` prints one array, `-c` the number
of chunks. Links are always inline (a chunk must stand alone, so
`--markdown-links` is refused, and so are `--markdown-headings` and
`--markdown-fence`: chunks are cut at `#` headings and keep ``` fences), while
the other `--markdown-*` flags, `--wrap` and `-b` apply. The objects are those of the MCP
`chunks` tool.

## Encodings

Input is decoded the way a browser would, minus HTTP headers: a byte-order mark
(UTF-8, UTF-16LE/BE) wins; then `--encoding`; then a `<meta charset>` (or
`<meta http-equiv=content-type>`) in the first 1024 bytes; then UTF-8 if the
bytes are valid UTF-8 (a character cut off at the very end still counts);
otherwise Windows-1252. `iso-8859-1`, `latin1` and `ascii` mean Windows-1252,
as in browsers. Other encodings are not supported: an unknown `--encoding`
label is a usage error (exit 2); a page that declares an unsupported charset is
decoded as UTF-8 if it is valid UTF-8, else as Windows-1252 with a warning.

## Lint

`domq lint [FILE]...` checks HTML (stdin when no file is given, or for `-`)
and prints one line per finding, in document order — the format editors and CI
problem matchers understand. A directory stands for its `.html` and `.htm`
files at any depth, and a quoted glob pattern (`'public/**/*.html'`: `*` and
`?` within a name, `**` for any number of directories) is expanded by `domq`
itself, the same in every shell and on Windows. Both skip names starting with
a dot (unless the pattern spells the dot out) and go in sorted order; a
directory or pattern without files is an error (exit 2).

```console
$ domq lint post.html
post.html:96:34: error: <a> link has no text or accessible name [empty-link]
post.html:290:13: warning: heading level skipped: <h4> after <h2> [heading-order]
$ domq lint tests/pages/messy.html
tests/pages/messy.html:5:1: note: <p> implicitly closed by <ul> [implicitly-closed]
tests/pages/messy.html:7:44: warning: missing </b> before </i> (<b> opened at 7:37) [mismatched-end-tag]
tests/pages/messy.html:7:54: warning: stray end tag with no matching open element: </b> [stray-end-tag]
```

| rule | level | finds |
|---|---|---|
| `img-alt` | error | `<img>` without `alt` (`alt=""` marks a decorative image; `aria-label`, `title`, `role=presentation` also count) |
| `empty-link` | error | `<a href>` / `<area href>` with no text, `aria-label`, `title` or image `alt` (hidden content does not count) |
| `empty-button` | error | `<button>` / `<input type=button>` with no text or accessible name |
| `duplicate-id` | error | an `id` already used — reported where it repeats, naming the first use |
| `missing-id-ref` | error | an `aria-labelledby`, `aria-describedby` or `<label for>` naming an `id` no element has |
| `html-lang` | error | `<html>` without `lang`, or with one that is no language tag (`en_US`; `en-US` is right) |
| `missing-title` | error | a document (it has `<html>`, `<head>` or a doctype) without a `<title>`, or with an empty one |
| `form-label` | error | `<input>`, `<select>` or `<textarea>` without a `<label>` (around it or `for` its id), `aria-label`, `aria-labelledby`, `title` or `placeholder`; hidden, submit, reset, button and image inputs need none |
| `iframe-title` | error | `<iframe>` / `<frame>` without a `title`, `aria-label` or `aria-labelledby` |
| `nested-interactive` | error | a link, button, form control or element with `tabindex` inside `<a href>` or `<button>` |
| `invalid-role` | error | a `role` with no valid ARIA role (WAI-ARIA, DPub and Graphics roles; abstract ones such as `widget` do not count, fallbacks after a valid one are fine) |
| `invalid-aria-attr` | error | an `aria-*` attribute that ARIA does not define, with the likely one (`aria-labeledby` → `aria-labelledby`) |
| `broken-link` | error | a relative `href`, `src`, `srcset`, `poster` or `data` URL to a file that does not exist (in files, not stdin; see [links](#check-the-links-of-a-static-site)) |
| `heading-order` | warning | a skipped heading level (`<h4>` right after `<h2>`) |
| `missing-anchor` | warning | an in-page link (`href="#x"`) to no `id` or `<a name>` (`#`, `#top`, `#/routes` and pages with a `<base href>` are not checked) |
| `positive-tabindex` | warning | a `tabindex` above 0, which moves the element ahead of the page's focus order |
| `table-header` | warning | a `<table>` of two or more rows and columns with no `<th>` (`role=presentation` marks a layout table) |
| `deprecated-element` | warning | an obsolete element (`<center>`, `<font>`, `<marquee>`, `<frame>`, `<tt>`, `<strike>`, …), with what to use instead; not inside SVG or MathML |
| `unclosed-element` | warning | an element whose end tag HTML requires, closed by another tag or never closed |
| `mismatched-end-tag` | warning | an end tag that also closed such elements (`<b><i>x</b>`) |
| `stray-end-tag`, `unterminated-tag`, `unterminated-comment`, `unterminated-cdata`, `unexpected-eof`, `bogus-comment`, `unexpected-equals-sign`, `parse-error` | warning | other markup the parser recovered from |
| `implicitly-closed` | note | an omitted *optional* end tag (`</li>`, `</p>`, `</td>`, …) — valid HTML |
| `unknown-entity` | note | an `&name;` or `&#…` that is no character reference, left as written |
| `missing-semicolon` | note | a character reference without its `;`, decoded anyway as browsers do (`&copy 2026`; also a URL in text: `?a=1&copy=2` reads as `?a=1©=2`) |
| `img-dimensions` | note | `<img>` without `width` and `height` (attributes, or `width` / `height` / `aspect-ratio` in its `style`): the page shifts when it loads |
| `button-type` | note | `<button>` in a form without `type` (or with an unknown one): it submits the form |
| `target-blank` | note | `target=_blank` to an `http(s)` URL without `rel=noopener` or `noreferrer` (current browsers imply it; older ones let the new page navigate yours), or with `rel=opener` |
| `unused-suppression` | note | a `<!-- domq-disable … -->` comment that suppresses nothing, or names an unknown rule (see below) |

Content inside a `hidden`, `aria-hidden="true"` or inline `display: none` /
`visibility: hidden` element is skipped by the name, `alt`, label, title, size
and heading checks (ids must still be unique, and markup rules such as
`invalid-role` still apply), and `<template>` content is a separate fragment
with its own ids and heading order. References may point into or out of
templates (scripts stamp them into the page), and an `aria-labelledby` only
names an element when one of its ids exists. `html-lang` and `missing-title`
only check documents: a fragment without `<html>`, `<head>` or a doctype has
neither.

Every parse error the parser recovers from is reported; the source positions of
the elements it closed decide whether it was valid HTML (a note) or a real
problem (a warning). Notes never fail a run, and `-q`/`--quiet` hides them.

`--allow RULE` stops reporting a rule, and `--deny RULE` reports it as an
error, so that it fails the run (a note too). Both repeat and take
comma-separated lists, and the last one given for a rule wins; an unknown rule
name is a usage error. When anything was reported, a summary line follows on
stderr (`--summary` prints it in every format, also when nothing was found):

```console
$ domq lint --allow heading-order --deny implicitly-closed public/*.html
public/post.html:96:34: error: <a> link has no text or accessible name [empty-link]
public/post.html:112:9: error: <li> implicitly closed by <li> [implicitly-closed]
2 errors, 0 warnings, 0 notes in 12 files
```

### Check the links of a static site

In files (not stdin), `domq lint` resolves every relative URL in `href`, `src`,
`srcset`, `poster` and `data` against the file's directory (or its
`<base href>`) and reports those that name no file (`broken-link`, an error),
the way a static host would serve them: the `?query` and `#fragment` are left
off, `%XX` escapes are decoded, a directory or a URL ending in `/` stands for
its `index.html`, and `about` may also be `about.html` (pretty URLs). Paths
starting with `/` are checked against `--root DIR`, the directory the site is
served from, and left alone without it. A `#fragment` into another page must
name an `id` or `<a name>` there (`missing-anchor`). Nothing goes over the
network: URLs with a scheme (`https:`, `mailto:`), `//host` URLs, template
placeholders (`{{ }}`, `{% %}`, `${ }`) and pages whose `<base href>` has a
scheme are skipped.

```console
$ domq lint -q --root public public/
public/index.html:12:5: error: href="/css/theme.css" is a broken link (no public/css/theme.css) [broken-link]
public/blog/post.html:40:9: error: href="../about" is a broken link (no public/about or public/about.html) [broken-link]
public/blog/post.html:52:3: warning: link to "../guide.html#install" has no target (public/guide.html has no such id or <a name>) [missing-anchor]
2 errors, 1 warning in 31 files
```

### Suppressions and `.domqlint`

To keep a known finding without turning its rule off everywhere, suppress it
with an HTML comment. `domq-disable-next-line` covers the line after the
comment, and `domq-disable` everything up to a `domq-enable` (or the end of the
file). They take rule names (commas or spaces between them; none means every
rule) and an optional reason after `--`. A finding sits where its element
starts. A suppression that suppresses nothing, or names an unknown rule, is
reported as an `unused-suppression` note:

```html
<!-- domq-disable-next-line img-alt -- product shots get alt text from the CMS -->
<img src="/p/123.jpg">
<!-- domq-disable heading-order, empty-link -->
...legacy markup...
<!-- domq-enable -->
```

Per-project rule levels live in a `.domqlint` file, read from the current
directory or else the nearest parent directory that has one (`--config FILE`
names another, `--no-config` reads none). Each line is `RULE = LEVEL`, with
LEVEL `off`, `note`, `warning` or `error`, and `#` starts a comment; there is
no other syntax to learn, and no parser dependency behind it:

```ini
# .domqlint
heading-order = off      # the CMS skips levels
img-dimensions = error
button-type = warning
```

Precedence, lowest first: each rule's default level, then `.domqlint`, then
`--allow` / `--deny` on the command line (the last word on a rule wins); inline
suppressions then drop single findings, whatever level their rule ends up with.
An unknown rule or level in the file stops the run with exit code 2, naming the
file and line.

### Formats, pre-commit and exit codes

`--format json` prints one JSON array of
`{"file", "line", "column", "level", "rule", "message"}` objects instead, and
`--format sarif` a [SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html)
log for GitHub code scanning (`github/codeql-action/upload-sarif`) and other
SARIF viewers: every rule with its default level, and one result per finding
with its rule, level, message, file (a relative URI) and start line and column.
Columns count characters, and lines end at `\n`, `\r\n` or `\r`.
`--encoding` works as above.

For [pre-commit](https://pre-commit.com), the repository ships a `domq-lint`
hook that runs `domq lint -q` on staged HTML files with the `domq` on your
`PATH`:

```yaml
repos:
  - repo: https://github.com/iamsaquib8/domq
    rev: vX.Y.Z   # a release tag; `pre-commit autoupdate` picks the latest
    hooks:
      - id: domq-lint
```

Exit codes: `0` no errors or warnings, `1` errors or warnings found (after
`.domqlint`, `--allow` and `--deny`), `2` bad usage, a bad `.domqlint` or an
unreadable file (the other files are still checked). To query an
element named `<lint>`, write `domq -- lint`.

## Diff

`domq diff A B` compares two documents element by element and prints what
changed, with a CSS path to each change, so a snapshot test of a rendered page
fails on content rather than on formatting. Attribute order, the order of
class names, whitespace in text (not in `<pre>` or `<textarea>`), comments
(unless `--comments`) and the doctype are not changes:

```console
$ domq diff before.html after.html
--- before.html
+++ after.html
@@ -6 +5 @@ body > main > h1: text
- Hello
+ Hello, world
@@ -7 +6 @@ body > main > p:nth-of-type(2): attributes
- class="intro"
+ class="lead"
@@ +9 @@ body > main > ul > li:nth-of-type(3): added
+ <li>Cocoa</li>
```

Each hunk gives the line in A (`-`) and B (`+`), the path (in B, or in A for a
removal) and what changed: `text`, `comment`, `attributes`, `added` or
`removed`. A changed element is paired with its old self by tag name, in
order; an element that moved is removed in one place and added in another.
`--json` prints an array of `{change, path, line_a, line_b, ...}` objects
(`old` and `new`, an attribute's `name`, or the `html` added or removed), and
`-q` / `--brief` only says whether the files differ. Either file may be `-` for
stdin.

Like `diff`, it exits `0` when the documents are the same, `1` when they
differ and `2` on bad usage or an unreadable file. Child lists are aligned
with Myers' algorithm on hashes of whole subtrees, with a cap on the work, so
a few changes in a large page cost about as much as parsing it. To query an
element named `<diff>`, write `domq -- diff`.

## llms.txt

`domq llms-txt DIR` reads the HTML pages of a site that is already built
(`public/`, `build/`, `site/`, …) and writes `llms.txt` and `llms-full.txt` into
it, following the [llms.txt proposal](https://llmstxt.org): an index of the
pages with a one-line summary each, grouped into sections, and every page's main
content as Markdown. It reads files only; nothing is fetched.

```console
$ mkdocs build && domq llms-txt site --base-url https://www.mkdocs.org/
domq: wrote site/llms.txt and site/llms-full.txt (4 pages)
$ cat site/llms.txt
# MkDocs

> Project documentation with Markdown.

## Pages

- [Welcome to MkDocs](https://www.mkdocs.org/)
- [Getting Started](https://www.mkdocs.org/getting-started/)

## User guide

- [Configuration](https://www.mkdocs.org/user-guide/configuration/)
- [Writing Your Docs](https://www.mkdocs.org/user-guide/writing-your-docs/)
```

A page is listed by its `<title>` (without the site name the titles share), its
meta description and its URL (its path without `index.html`, after
`--base-url`; without it, links start with `/`). 404 pages, redirects, pages
marked `noindex` and pages with nothing to read are left out, and so is what
`--exclude PATTERN` matches; `--optional PATTERN` lists pages in the
`Optional` section agents may skip. `PAGE` arguments after `DIR` (files,
directories or quoted patterns, relative to it) choose the pages and their
order; by default it is every `.html` file, in the order of their URLs.
`--title`, `--description` and `-o DIR` override the heading, the summary and
where the files go. Exit codes: `0` written, `1` written but some pages could
not be read, `2` bad usage, no pages or a write error. See
[llms.txt for a docs site](https://iamsaquib8.github.io/domq/docs/cookbook/llms-txt.html)
for Docusaurus and MkDocs.

## MCP server

`domq mcp` serves the [Model Context Protocol](https://modelcontextprotocol.io)
on stdin/stdout, so an AI agent can parse and query HTML it already has:

```sh
claude mcp add domq -- domq mcp        # Claude Code
codex mcp add domq -- domq mcp         # Codex CLI
```

```json
{ "mcpServers": { "domq": { "command": "domq", "args": ["mcp"] } } }
```

(the JSON form is for Claude Desktop, Cursor, VS Code, Windsurf and most other
clients). The WASI build works too: `"command": "wasmtime", "args":
["domq.wasm", "mcp"]`.

| Tool | Arguments (besides `html` or `path`) | Returns |
|---|---|---|
| `markdown` | `selector`, `main`, `base_url`, `links`, `images`, `drop_data_uris`, `skip_tags`, `keep_tags`, `preset`, `frontmatter`, `max_chars` (40000), `offset` | Markdown of the page, or of each match; `{markdown, estimated_tokens, truncated, next_offset, total_chars}` |
| `text` | `selector`, `main`, `max_chars` (40000), `offset` | readable text; `{text, estimated_tokens, truncated, next_offset, total_chars}` |
| `select` | `selector`, `limit` (50), `cursor`, `include_html`, `max_chars` (1000) | `{count, next_cursor, truncated, matches: [{tag, attrs, text, html?}]}` |
| `extract` | `fields` (name → spec, as in `-e`), `selector`, `base_url`, `limit` (100), `cursor` | `{count, next_cursor, results: [{…}]}`, one object per match of `selector` |
| `chunks` | `max_chars` (2000), `selector`, `main`, `base_url`, `links`, `images`, `drop_data_uris`, `skip_tags`, `keep_tags`, `preset`, `limit` (20), `cursor` | `{count, next_cursor, chunks: [{context, heading_path, markdown, estimated_tokens}]}` |
| `links` | `selector`, `region`, `base_url`, `limit` (200), `cursor` | `{count, next_cursor, links: [{url, text}]}`; `region` keeps one part of the page, as `--region` |
| `forms` | `selector`, `base_url`, `limit` (20), `cursor` | `{count, next_cursor, forms: [{action, method, enctype, id, name, fields, submit_buttons}]}`, as `--forms` prints them |
| `metadata` | `base_url` | the `--meta` object |
| `tables` | `selector` (`table`), `limit` (20), `cursor` | `{count, next_cursor, tables: [{rows: [[cell, …]]}]}` |
| `outline` | `selector`, `limit` (200), `cursor` | `{count, next_cursor, outline: [{ref, role, name, level, selector, href, tag, depth, source_range}]}`, plus the indented text outline |
| `lint` | `include_notes`, `limit` (200), `cursor` | `{errors, warnings, notes, count, next_cursor, findings: [{line, column, level, rule, message}]}` |

Long results come in pages: `markdown` and `text` return `max_chars`
characters from `offset` and say where the next part starts (`next_offset`);
the list tools return `limit` items and a `next_cursor` to pass back as
`cursor`. A cursor belongs to the call that made it: pass it back with the
same list-defining arguments and the same page content, or the call is
refused, so a cursor cannot walk a list it was not made for. `limit` is
the one argument that may change between pages: it cuts the list into
pages, it does not change what the list is.

All tools are read-only (`readOnlyHint`) and closed-world: they work on the
`html` argument alone and never fetch URLs. Started with `--allow-read DIR`
(repeatable; off by default), they take the `path` of a file under DIR
instead, so the agent need not copy the markup into its call; paths with
`..`, symlinks out of DIR and anything but regular files are refused. JSON
results come as
`structuredContent` (with an `outputSchema`) and as text. An invalid selector
or argument is a tool error whose message points at the problem, so the model
can fix it and retry.

Limits keep one page or one result from exhausting the server or flooding
the model's context: `--max-input-bytes` (default `10M`) refuses larger
pages, `--max-nodes` (`1000000`) and `--max-depth` (`512`) are the parse
budget (a result from a page over it covers what fits, and says so with a
note and `input_truncated: true`), and `--max-output-bytes` (`1M`) turns a
larger result into an error that asks for less.

Over HTTP: `domq mcp --http 8808` serves the same tools over MCP's
Streamable HTTP transport at `http://127.0.0.1:8808/mcp` (stateless, JSON
responses), and `domq serve [ADDR]` offers them as plain REST endpoints
(`POST /markdown`, `/extract`, …; the arguments as a JSON body, or the HTML
as the body and the arguments in the query). Both bind to 127.0.0.1 unless
told otherwise, refuse web pages from other origins and other `Host` names
(DNS rebinding), and limit request size and time. There is no
authentication: see `domq serve --help`.

The server speaks MCP 2026-07-28 (per-request `_meta`, `server/discover`) and
the handshake-based revisions 2025-11-25, 2025-06-18, 2025-03-26 and
2024-11-05, on the same connection. To query an element named `<mcp>`, write
`domq -- mcp`.

## Selectors

Type, `*`, `.class`, `#id`, `[attr]`, `[attr=v]`, `^=`, `$=`, `*=`, `~=`, `|=`
(with the `i` flag), the ` `, `>`, `+`, `~` combinators, `:first-child`,
`:last-child`, `:nth-child(2n+1)`, `:nth-of-type()`, `:not()`, `:is()`, `:has()`,
`:empty`, `:root`, and the scraping-friendly `:contains("text")`.

An invalid selector is reported with a caret under the problem, and habits
from other tools get a hint: jQuery's `:first` or `:eq(2)` (try
`:first-of-type`, `:nth-of-type(3)` for sibling positions, or `-1` for the first
match; to index the full result set, select all matches and index the results),
Scrapy's `::text` and `::attr(href)` (use `-t` and `-a href`, or `@href` in an
`-e` field), and XPath.

## Coming from htmlq?

`-a`, `-t`, `-p`, `-w`, `-r`, `-b`, `-B`, `-f`, `-o` work the same way. Two
differences: `--text` prints *readable* text (paragraphs on their own lines,
`<script>`/`<style>` dropped) rather than raw text-node contents, and with no
selector `domq` uses the whole document instead of `html` (so fragments work).

## License

MIT
