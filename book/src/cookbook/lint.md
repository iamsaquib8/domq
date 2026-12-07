# Check HTML for accessibility problems in CI

`domq lint` checks HTML for common accessibility and markup problems and
prints one line per finding, in the `file:line:col` format editors and CI
problem matchers understand:

```console
$ domq lint public/
public/post.html:96:34: error: <a> link has no text or accessible name [empty-link]
public/post.html:290:13: warning: heading level skipped: <h4> after <h2> [heading-order]
2 errors, 1 warning, 0 notes in 12 files
```

A directory stands for every `.html` and `.htm` file in it, at any depth. A
quoted glob pattern is expanded by `domq` itself, so `**` works without bash's
`globstar` and on Windows too: `domq lint 'public/**/*.html'`, or
`'docs/*/index.htm?'` (use double quotes in Windows Command Prompt, e.g.
`domq lint "public/**/*.html"`; `*` and `?` match within a name, `**` any number
of directories). Both skip names that start with a dot, unless the pattern spells
the dot out, and check files in sorted order.

It exits with 1 when it finds errors or warnings (notes never fail a run),
and 2 on bad usage, an unreadable file, or a directory or pattern without
files.

| Rule | Level | Finds |
|---|---|---|
| `img-alt` | error | `<img>` without `alt` (`alt=""` marks a decorative image) |
| `empty-link` | error | a link without text, `aria-label`, `title` or image `alt` |
| `empty-button` | error | a button without an accessible name |
| `duplicate-id` | error | an `id` used twice |
| `missing-id-ref` | error | an `aria-labelledby`, `aria-describedby` or `<label for>` naming an `id` that does not exist |
| `html-lang` | error | `<html>` without a `lang` that is a language tag |
| `missing-title` | error | a document without a `<title>`, or with an empty one |
| `form-label` | error | an `<input>`, `<select>` or `<textarea>` that nothing labels |
| `iframe-title` | error | an `<iframe>` or `<frame>` without a `title` |
| `nested-interactive` | error | a link, button, form control or `tabindex` element inside a link or button |
| `invalid-role` | error | a `role` with no valid ARIA role |
| `invalid-aria-attr` | error | an `aria-*` attribute that ARIA does not define (`aria-labeledby`) |
| `broken-link` | error | a relative link or resource URL to a file that does not exist (see [below](#check-the-links-of-a-static-site)) |
| `heading-order` | warning | a skipped heading level |
| `missing-anchor` | warning | an in-page link (`href="#x"`) whose target does not exist |
| `positive-tabindex` | warning | a `tabindex` above 0 |
| `table-header` | warning | a table of two or more rows and columns without `<th>` |
| `deprecated-element` | warning | an obsolete element such as `<center>` or `<font>` |
| `unclosed-element` | warning | an element whose required end tag is missing |
| `mismatched-end-tag` | warning | an end tag that closed mis-nested elements |
| `stray-end-tag`, `unterminated-tag`, `bogus-comment`, … | warning | other markup the parser recovered from |
| `implicitly-closed` | note | an omitted optional end tag (valid HTML) |
| `unknown-entity` | note | an `&name;` that is no character reference |
| `missing-semicolon` | note | a character reference without its `;` (often a URL pasted into text) |
| `img-dimensions` | note | an `<img>` without `width` and `height`, so the page shifts as it loads |
| `button-type` | note | a `<button>` in a form without `type`, so it submits the form |
| `target-blank` | note | `target=_blank` to an `http(s)` URL without `rel=noopener` (for older browsers), or with `rel=opener` |
| `unused-suppression` | note | a `domq-disable` comment that suppresses nothing (see [below](#suppress-single-findings)) |

The rules cover what people compare against markuplint, HTMLHint,
html-validate and axe-core's static checks. Notes are valid HTML that may
still be a mistake; they never fail a run, but `--deny` turns any of them into
an error (`--deny img-dimensions,button-type`).

Content inside a `hidden`, `aria-hidden="true"` or inline `display: none`
element needs no name, `alt`, label, title or size and does not count toward
the heading order, and `<template>` content has its own ids and heading order,
so template-heavy pages (Alpine, Vue, web components) do not trip over content
that is not on the page yet. `html-lang` and `missing-title` look at whole
documents only, so partials and fragments are not asked for a `<title>`:

```console
$ printf '<!doctype html>\n<html><head></head>\n<body><input name=q><a href=/><button>Go</button></a>' | domq lint -q
<stdin>:2:1: error: <html> has no lang attribute [html-lang]
<stdin>:2:7: error: document has no <title> [missing-title]
<stdin>:3:7: error: <input> has no label [form-label]
<stdin>:3:31: error: <button> is inside another interactive element (<a> at 3:21) [nested-interactive]
4 errors, 0 warnings in 1 file
```

An `aria-labelledby` only counts as a link's or button's name when one of its
ids exists, so a reference to nothing is reported twice: as `missing-id-ref`
and as the missing name. In-page links skip `#`, `#top`, client-side routes
(`#/path`, `#!/path`) and pages with a `<base href>` (where `#x` points at
another page):

```console
$ printf '<a href=/ aria-labelledby=nothere></a>\n<a href=#content>Skip</a>' | domq lint
<stdin>:1:1: error: <a> link has no text or accessible name [empty-link]
<stdin>:1:1: error: aria-labelledby refers to id "nothere", which does not exist [missing-id-ref]
<stdin>:2:1: warning: in-page link to "#content" has no target (no such id or <a name>) [missing-anchor]
2 errors, 1 warning, 0 notes in 1 file
```

`-q` hides notes; `--format json` prints a JSON array of
`{file, line, column, level, rule, message}`, and `--format sarif` a SARIF
2.1.0 log (see [GitHub code scanning](#github-code-scanning)).

## Adopt it on an existing site

Turn off the rules your site cannot satisfy yet with `--allow`, and make the
ones you care most about fail the run with `--deny` (it reports the rule as an
error, notes included). Both repeat and take comma-separated lists; the last
one given for a rule wins, and a misspelled rule name is a usage error:

```console
$ domq lint --allow heading-order,implicitly-closed --deny missing-semicolon public/*.html
public/post.html:96:34: error: <a> link has no text or accessible name [empty-link]
public/post.html:140:22: error: character reference without its ';' [missing-semicolon]
2 errors, 0 warnings, 0 notes in 12 files
```

The last line, on stderr, sums up the run whenever anything was reported;
`--summary` prints it in every format, also on a clean run.

### Keep the settings in a `.domqlint`

Rather than repeating `--allow` and `--deny` in every script, put the levels in
a `.domqlint` file at the root of the project. `domq lint` reads the one in the
current directory, or else in the nearest parent directory (`--config FILE`
names another, `--no-config` reads none). One `RULE = LEVEL` per line, LEVEL
being `off`, `note`, `warning` or `error`:

```ini
# .domqlint
heading-order = off       # the CMS skips heading levels
implicitly-closed = off
img-dimensions = error    # we care about layout shift
```

`--allow` and `--deny` still override the file for one run, and the last word
on a rule wins. A misspelled rule or level stops the run with exit code 2 and
names the line:

```console
$ domq lint public/
domq: .domqlint:2: unknown lint rule 'heading-ordre' (did you mean 'heading-order'?)
```

### Suppress single findings

When one finding is known and accepted, suppress it where it is, with an HTML
comment, instead of turning the rule off for the whole site:

```html
<!-- domq-disable-next-line img-alt -- alt text comes from the CMS at runtime -->
<img src="/product/123.jpg" width="640" height="480">

<!-- domq-disable heading-order, empty-link -->
<div class="legacy-widget">...</div>
<!-- domq-enable -->
```

`domq-disable-next-line` covers the line after the comment; `domq-disable`
covers everything up to a `domq-enable` (or the end of the file), and
`domq-enable RULE` ends a single rule's region. Without rule names, a comment
covers every rule; a reason may follow `--`. A finding sits where its element
starts, so put the comment on the line above the start tag. Suppressions win
over `--deny`, and a suppression that no longer suppresses anything (or names
an unknown rule) shows up as an `unused-suppression` note, so stale ones do not
pile up:

```console
$ domq lint page.html
page.html:7:1: note: domq-disable-next-line img-alt suppresses nothing [unused-suppression]
0 errors, 0 warnings, 1 note in 1 file
```

`domq mcp`'s `lint` tool honours the same comments.

## Check the links of a static site

Static-site builds break links silently: a renamed page, a moved image, a
heading whose `id` changed. Lint the built site and `domq` checks every
relative URL in `href`, `src`, `srcset`, `poster` and `data` against the files
on disk, with no network and no separate link checker:

```console
$ domq lint -q --root public public/
public/index.html:12:5: error: href="/css/theme.css" is a broken link (no public/css/theme.css) [broken-link]
public/blog/post.html:40:9: error: href="../about" is a broken link (no public/about or public/about.html) [broken-link]
public/blog/post.html:52:3: warning: link to "../guide.html#install" has no target (public/guide.html has no such id or <a name>) [missing-anchor]
2 errors, 1 warning in 31 files
```

A URL is resolved the way a static host serves it:

- against the page's directory, or its `<base href>`;
- without its `?query` and `#fragment`, and with `%XX` escapes decoded
  (`logo%20dark.png` is `logo dark.png`);
- a directory, or a URL ending in `/`, stands for its `index.html` (or
  `index.htm`);
- `about` may also be `about.html`, for hosts that serve pretty URLs;
- a path starting with `/` starts at `--root DIR`, the directory the site is
  served from (without `--root` those links are not checked), and `..` stops at
  that root, as it does in a browser.

A `#fragment` into another page must name an `id` or `<a name>` in it
(`missing-anchor`, like in-page links). Links are only checked in files, not on
stdin, and never over the network: URLs with a scheme (`https:`, `mailto:`),
`//host` URLs, template placeholders (`{{ }}`, `{% %}`, `${ }`) and pages whose
`<base href>` has a scheme are left alone. `broken-link` is a rule like the
others: `--allow broken-link` turns it off, and a
`<!-- domq-disable-next-line broken-link -->` accepts one link that is only
there after deployment.

## pre-commit

The repository ships a [pre-commit](https://pre-commit.com) hook, `domq-lint`,
that runs `domq lint -q` on the staged `.html` and `.htm` files. It uses the
`domq` on your `PATH` ([install it](../install.md#command-line) with Homebrew, a release
binary or `cargo install domq-cli`). In `.pre-commit-config.yaml`:

```yaml
repos:
  - repo: https://github.com/iamsaquib8/domq
    rev: vX.Y.Z   # a release tag; `pre-commit autoupdate` picks the latest
    hooks:
      - id: domq-lint
        # args: [--allow=heading-order, --]   # any `domq lint` option; keep `--` last so filenames starting with `-` are not read as options
```

Then `pre-commit run domq-lint --all-files` checks every HTML file in the
repository, and `pre-commit install` runs the hook on each commit. To try it
before adding it: `pre-commit try-repo https://github.com/iamsaquib8/domq
domq-lint --all-files`.

## GitHub Actions

Turn the JSON report into annotations on the pull request's lines:

```yaml
- name: Lint the built site
  shell: bash   # with pipefail, so findings fail the step
  run: |
    curl -sSfL https://github.com/iamsaquib8/domq/releases/download/v0.7.0/domq-v0.7.0-x86_64-unknown-linux-musl.tar.gz | tar xz
    ./domq-v0.7.0-x86_64-unknown-linux-musl/domq lint -q --format json public/*.html \
      | jq -r '.[] | "::\(if .level == "error" then "error" else "warning" end) file=\(.file),line=\(.line),col=\(.column)::\(.message) [\(.rule)]"'
```

## GitHub code scanning

`--format sarif` writes a [SARIF 2.1.0](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html)
log. Upload it, and the findings show up as code scanning alerts in the
repository's Security tab and as annotations on pull requests (GitHub can only
annotate lines present in the PR diff). File paths stay relative, so run `domq`
from the repository root; if `public/` is built rather than committed, run the
site build step first:

```yaml
jobs:
  lint:
    runs-on: ubuntu-latest
    permissions:
      contents: read
      security-events: write   # to upload the SARIF log
    steps:
      - uses: actions/checkout@v7
      - run: cargo install --locked domq-cli
      - name: Lint tracked HTML
        run: domq lint --format sarif docs/ > domq-lint.sarif
      - uses: github/codeql-action/upload-sarif@v4
        if: always()   # upload the alerts even when lint fails the job
        with:
          sarif_file: domq-lint.sarif
          category: domq-lint
```

Each result carries its rule, level (`--deny` and `--allow` apply), message,
file and start line and column (counted in characters: the log says
`"columnKind": "unicodeCodePoints"`).

A reusable action is on the
[roadmap](https://github.com/iamsaquib8/domq/blob/main/ROADMAP.md).
