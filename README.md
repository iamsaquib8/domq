<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <img src="docs/assets/banner-light.svg" width="100%" alt="domq — messy HTML in, clean tree, text, Markdown, or JSON out">
</picture>

A tiny, zero-dependency, never-panicking HTML parser with CSS selectors —
for Rust, your shell, JavaScript (~58 KB gzipped WebAssembly, ~80 KB with
reader mode and extraction) and Python.

[![crates.io](https://img.shields.io/crates/v/domq.svg?logo=rust)](https://crates.io/crates/domq)
[![npm](https://img.shields.io/npm/v/domq-wasm.svg?logo=npm)](https://www.npmjs.com/package/domq-wasm)
[![PyPI](https://img.shields.io/pypi/v/domq.svg?logo=pypi&logoColor=white)](https://pypi.org/project/domq/)
[![docs.rs](https://img.shields.io/docsrs/domq?logo=docs.rs)](https://docs.rs/domq)
[![CI](https://github.com/iamsaquib8/domq/actions/workflows/ci.yml/badge.svg)](https://github.com/iamsaquib8/domq/actions/workflows/ci.yml)
![dependencies](https://img.shields.io/badge/dependencies-0-success)
![no_std](https://img.shields.io/badge/no__std-yes-success)
![unsafe](https://img.shields.io/badge/unsafe-forbidden-success)
[![MSRV](https://img.shields.io/badge/MSRV-1.88-blue)](https://iamsaquib8.github.io/domq/docs/install.html)
[![license](https://img.shields.io/github/license/iamsaquib8/domq)](./LICENSE)

[**▶ Playground**](https://iamsaquib8.github.io/domq/) ·
[**Guide**](https://iamsaquib8.github.io/domq/docs/) ·
[Rust docs](https://docs.rs/domq) ·
[CLI](./cli) ·
[JavaScript](./wasm) ·
[Python](./python) ·
[Roadmap](./ROADMAP.md) ·
[Support](./.github/SUPPORT.md)

<img src="docs/assets/demo.svg" width="760" alt="Terminal demo: domq lists links, converts HTML to Markdown, counts images without alt text, and pretty-prints unclosed list items.">

</div>

> **Renamed in 0.4:** formerly `dom-tree-rs` (crates.io, PyPI), `domtree-cli`,
> and `dom-tree-wasm` (npm). It is now **`domq`** everywhere.

## Pick your entry point

| Surface | Install | Docs |
|---|---|---|
| **Rust library** (`no_std + alloc`, zero deps) | `cargo add domq` | [docs.rs](https://docs.rs/domq) · [install & features](https://iamsaquib8.github.io/domq/docs/install.html) |
| **CLI** (`htmlq`-compatible, lint, diff, `llms-txt`) | `cargo install domq-cli` · `brew install iamsaquib8/tap/domq` | [CLI docs](./cli) · [guide](https://iamsaquib8.github.io/domq/docs/cli.html) |
| **JavaScript / WASM** (Node, Bun, Deno, Workers, browser) | `npm install domq-wasm` | [wasm docs](./wasm) · [API](https://iamsaquib8.github.io/domq/docs/javascript.html) |
| **Python** (abi3 wheels, Python ≥ 3.11) | `pip install domq` | [python docs](./python) · [API](https://iamsaquib8.github.io/domq/docs/python.html) |
| **MCP server** (read-only HTML tools for AI agents) | `claude mcp add domq -- domq mcp` | [MCP guide](https://iamsaquib8.github.io/domq/docs/mcp.html) |

Prebuilt CLI binaries and a WASI build (`domq.wasm`) are attached to every
[GitHub release](https://github.com/iamsaquib8/domq/releases).

## Examples

**Rust** — parse, select, and convert to Markdown:

```rust
let dom = domq::parse(r#"<ul id=links><li><a href="/a">One</a><li><a href="/b">Two</a></ul>"#);
let hrefs: Vec<_> = dom.select("#links a[href]").filter_map(|a| a.attr("href")).collect();
assert_eq!(hrefs, ["/a", "/b"]); // missing </li>s recovered

let md = domq::parse("<h2>Notes</h2><p>Some <b>bold</b> text</p>").to_markdown();
assert_eq!(md, "## Notes\n\nSome **bold** text");
```

**Shell** — extract articles, structured JSONL, or lint pages in CI:

```sh
curl -sL https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/ | domq --main --markdown
curl -sL https://news.ycombinator.com | domq --jsonl -e title=a -e url=a@href 'tr:has(a)'
domq lint public/
```

**JavaScript & Python** — same engine from npm or PyPI:

```js
import init, { select, mainContent } from "domq-wasm/extract";
await init(); // browsers and Workers; harmless in Node
const links = select(html, "a[href]");
const article = mainContent(html)?.markdown;
```

```python
import domq
doc = domq.parse(html)
markdown = doc.main_content().to_markdown()
```

## Measured

CI regenerates and checks the conformance and reader-mode reports on every PR
([how they are measured](https://iamsaquib8.github.io/domq/docs/measured.html)):

| Suite | Result | Report |
|---|---|---|
| html5lib tree-construction (1,959 tests) | **0 panics**, 65.3% same structure (no implied `<html>`/`<body>`) | [docs/conformance.md](./docs/conformance.md) |
| AEB article extraction (181 articles) | **0.900 F1** (trafilatura 0.958, Readability.js 0.947, dom_smoothie 0.865) | [docs/reader-mode.md](./docs/reader-mode.md) |
| WCXB dev / test (2,008 pages, 7 types) | **0.793 / 0.832 F1** (trafilatura 0.791 / 0.833, Readability 0.675 / 0.726) | [docs/reader-mode.md](./docs/reader-mode.md) |

On real pages, parsing is 5.8–9.1× faster than `scraper` with 6–23 allocations
per parse (`tl` and `astral-html` are faster — see
[benchmarks/](./benchmarks)).

## Scope and docs

- **Never panics** on arbitrary bytes (`#![forbid(unsafe_code)]`, proptested,
  and fuzzed), **zero default runtime dependencies**, **`no_std + alloc`**,
  **MSRV 1.88** (edition 2024).
- **Not a WHATWG tree builder or HTML sanitizer:** use
  [`html5ever`](https://crates.io/crates/html5ever)/[`scraper`](https://crates.io/crates/scraper)
  for browser-exact trees, [`tl`](https://crates.io/crates/tl) for raw speed, or
  [`ammonia`](https://crates.io/crates/ammonia) to sanitize untrusted HTML.
- **Full guide:**
  [cookbook](https://iamsaquib8.github.io/domq/docs/cookbook/scraping.html) ·
  [surfaces & parity](https://iamsaquib8.github.io/domq/docs/surfaces.html) ·
  [selectors](https://iamsaquib8.github.io/domq/docs/selectors.html) ·
  [Cargo features, MSRV & output stability](https://iamsaquib8.github.io/domq/docs/install.html) ·
  [migrating from htmlq / scraper / BeautifulSoup / cheerio](https://iamsaquib8.github.io/domq/docs/migrating/htmlq.html)
- **Internals & comparisons:**
  [architecture](./docs/ARCHITECTURE.md) ·
  [landscape](./docs/landscape.md) ·
  [benchmarks](./benchmarks) ·
  [changelog](./CHANGELOG.md) ·
  [non-goals](./ROADMAP.md#non-goals)

## Contributing

Issues and PRs are welcome! Start with [CONTRIBUTING.md](./CONTRIBUTING.md)
(including how code is built with AI assistance and reviewed),
[`.github/SUPPORT.md`](./.github/SUPPORT.md), the
[code of conduct](./CODE_OF_CONDUCT.md), and [SECURITY.md](./SECURITY.md) for
private vulnerability reporting.

## License

MIT — see [LICENSE](./LICENSE). We intentionally stay single-licensed MIT
across all crates and packages.
