# AI agents (MCP)

`domq mcp` runs the CLI as a [Model Context Protocol](https://modelcontextprotocol.io)
server over stdio. An agent that has fetched a page hands its HTML to domq
and gets back what it needs (the article as Markdown, a list of fields, the
links) instead of spending its context on raw markup.

## Set up

```sh
claude mcp add domq -- domq mcp        # Claude Code
codex mcp add domq -- domq mcp         # Codex CLI
```

For Claude Desktop, Cursor, VS Code, Windsurf and most other clients, add it
to the MCP configuration:

```json
{ "mcpServers": { "domq": { "command": "domq", "args": ["mcp"] } } }
```

The WASI build works too: `"command": "wasmtime", "args": ["domq.wasm", "mcp"]`.

## Tools

| Tool | Arguments (besides `html` or `path`) | Returns |
|---|---|---|
| `markdown` | `selector`, `main`, `base_url`, `links`, `images`, `drop_data_uris`, `skip_tags`, `keep_tags`, `preset`, `frontmatter`, `max_chars` (40000), `offset` | the page, or each match, as Markdown; with `frontmatter: true`, behind the page's metadata as YAML frontmatter. Also `{markdown, estimated_tokens, truncated, next_offset, total_chars}` |
| `text` | `selector`, `main`, `max_chars` (40000), `offset` | readable text. Also `{text, estimated_tokens, truncated, next_offset, total_chars}` |
| `outline` | `selector`, `limit` (200), `cursor` | `{count, next_cursor, outline: [{ref, role, name, level, selector, href, tag, depth, source_range}]}` |
| `select` | `selector`, `limit` (50), `cursor`, `include_html`, `max_chars` (1000) | `{count, next_cursor, truncated, matches: [{tag, attrs, text, html?}]}` |
| `extract` | `fields` (name → spec, as in `domq -e`), `selector`, `base_url`, `limit` (100), `cursor` | `{count, next_cursor, results: [{…}]}`, one object per match of `selector` |
| `chunks` | `max_chars` (2000), `selector`, `main`, `base_url`, `links`, `images`, `drop_data_uris`, `skip_tags`, `keep_tags`, `preset`, `limit` (20), `cursor` | `{count, next_cursor, chunks: [{context, heading_path, markdown, estimated_tokens}]}` |
| `links` | `selector`, `region` (`content`, `navigation`, `header`, `footer`, `sidebar`, `pagination`, `other`), `base_url`, `limit` (200), `cursor` | `{count, next_cursor, links: [{url, text}]}` |
| `forms` | `selector`, `base_url`, `limit` (20), `cursor` | `{count, next_cursor, forms: [{action, method, enctype, id, name, fields: [{name, type, label, value, required, disabled, readonly, checked?, options?}], submit_buttons: [{name, value, label, action, method, disabled}]}]}` |
| `metadata` | `base_url` | title, description, canonical, OpenGraph, JSON-LD, feeds, … |
| `tables` | `selector` (default `table`), `limit` (20), `cursor` | `{count, next_cursor, tables: [{rows: [[cell, …]]}]}` |
| `lint` | `include_notes`, `limit` (200), `cursor` | `{errors, warnings, notes, count, next_cursor, findings: [{line, column, level, rule, message}]}` |

`main: true` keeps only the article ([reader mode](cookbook/reader-mode.md));
`base_url` makes relative links absolute (and form actions: a form without
one submits to `base_url` itself). `preset: "llm"` writes Markdown
for a prompt: no empty, in-page or redundant links, heading permalinks,
tracking parameters, SVG images or `data:` URIs, and images as their alt text
(`links`, `images` and `drop_data_uris`, when given, apply on top).
`skip_tags` leaves elements out with their content (`["nav", "aside"]`),
and `keep_tags` writes them as raw HTML (`["sup", "sub"]`).
`estimated_tokens` is a heuristic (about four characters a token), not a
tokenizer count: see [the method](cookbook/reader-mode.md#for-a-prompt-the-llm-preset-and-a-token-estimate). A worked example, from `outline` to
`extract`, is in [Give an agent a page](cookbook/agent-page.md).

## Read pages from files

Passing a 300 KB page as `html` makes the agent copy all of it into its tool
call. With `--allow-read DIR`, every tool takes a `path` instead: the file is
read on the server, and the markup never passes through the model.

```sh
claude mcp add domq -- domq mcp --allow-read /tmp/agent-cache
```

Pair it with a fetch tool that saves pages to that directory (or have the
agent `curl -o /tmp/agent-cache/page.html …`), then call
`markdown {"path": "page.html", "main": true}`. A relative `path` is looked
up in each allowed directory in turn; an absolute one must lie inside one.
`--allow-read` can be given more than once.

Reading is **off by default**, and limited to regular files under the
allowed directories: a `path` with a `..` component is refused, and so is
one that resolves (symlinks followed, both sides canonicalized) to anything
outside them, as are directories, devices and files larger than
`--max-input-bytes`. Files are decoded as the CLI decodes them (BOM,
`<meta charset>`, UTF-8, else Windows-1252). Allow only directories that you
and the tool that saves pages write to: see [the security
notes](https://github.com/iamsaquib8/domq/blob/main/SECURITY.md#domq-mcp-files-and-sockets).

## Long results come in pages

A tool result has to fit in the model's context, so long ones come a page at
a time, and every page says how to get the next:

- `markdown` and `text` return at most `max_chars` characters (40,000 by
  default, about 10,000 tokens; `0` for no limit) starting at character
  `offset`. A part that is cut ends at a line break (or a space) when there
  is one in its second half. The result has `truncated`, `next_offset` (the
  `offset` of the next part, or `null`) and `total_chars`, and a second text
  block tells the model how to continue. The parts put together are exactly
  the whole.
- `select`, `links`, `chunks`, `outline`, `tables`, `extract` and `lint`
  return at most `limit` items, with `count` (how many there are in all) and
  `next_cursor`: pass it back as `cursor`, with the same list-defining
  arguments and the same page content, for the next page (`null` on the
  last one). `limit` is the one argument that may change between pages:
  it cuts the list into pages, it does not change what the list is.
  `outline` writes its page of the text outline, refs and all, and a
  note with the cursor.

Cursors and offsets hold no state on the server: a call with the same
arguments and the next cursor gets the next page. A cursor belongs to the
call that made it: it carries a checksum of the tool, the arguments that
decide what the list is and the page it read, so a cursor passed with
another tool, another page or another set of arguments is refused with a
tool error, instead of returning a page of a list that was never asked
for.

## Limits

`domq mcp` takes options that keep one page, or one result, from exhausting
the server or flooding the client:

| Option | Default | What it does |
|---|---|---|
| `--allow-read DIR` | off | tools may read a page from a file under DIR, given as `path` ([above](#read-pages-from-files)) |
| `--max-input-bytes SIZE` | `10M` | a larger `html` argument (or file) is refused with a tool error |
| `--max-nodes N` | `1000000` | each page is parsed into at most N nodes |
| `--max-depth N` | `512` | elements of a page nest at most N deep |
| `--max-output-bytes SIZE` | `1M` | a larger result is replaced by a tool error that asks for less (a narrower selector, a smaller `limit` or `max_chars`, or the next page) |

Sizes take `K`, `M` and `G` suffixes (1024-based). A JSON-RPC message
larger than six times `--max-input-bytes` plus 1 MiB (room for escapes) is
not read: it gets an `Invalid Request` error, and the server goes on with the
next one.

```json
{ "mcpServers": { "domq": { "command": "domq", "args": ["mcp", "--max-input-bytes", "2M"] } } }
```

## Safety

- Every tool is **read-only** and **closed-world**: it works on the `html`
  argument alone and never fetches URLs or runs scripts. It reads a file
  only when the server runs with `--allow-read`, and only under the
  directories it names.
- Text and Markdown output leave out content a browser never shows:
  elements with `hidden`, inline `display: none` or `visibility: hidden`,
  `<template>`, comments, scripts and styles. Text hidden in other ways
  (CSS classes, `opacity: 0`, off-screen positioning, a zero font size) is
  **not** detected, so treat page text as untrusted input either way.
- Invalid selectors and arguments come back as tool errors whose message
  points at the problem, so the model can correct itself.
- Every page is parsed within a budget (`domq::parse_with`): 1,000,000
  nodes and elements nested at most 512 deep by default (see
  [Limits](#limits)). What is past it is left out (whole elements, never half
  of one), and the result says so: a text block tells the model, and
  `input_truncated: true` is added to the structured result. A million nodes
  is about 50 MB of tree, so one hostile page cannot exhaust the server.

## Over HTTP

For hosted agents and clients that cannot start a process, `domq mcp --http
ADDR` serves the same tools over MCP's **Streamable HTTP** transport instead
of stdio:

```sh
domq mcp --http 8808          # http://127.0.0.1:8808/mcp
```

It is one endpoint, `/mcp`: each POST carries a JSON-RPC message and gets
the reply as `application/json` (a notification gets `202 Accepted`). The
server is stateless: it hands out no session ids and offers no SSE stream,
so a GET is `405`. It checks `Content-Type`, `Accept` and
`MCP-Protocol-Version` as the spec asks.

`domq serve [ADDR]` (default `127.0.0.1:8808`) offers the tools as plain
REST endpoints, for n8n, Zapier, or a Go or Ruby service with no MCP client:
`POST /markdown`, `/text`, `/extract`, `/chunks`, `/outline` and the rest,
with the tool's arguments as a JSON object, or as query parameters with the
HTML itself as the body. The answer is the tool's JSON result; a mistake is
a `400` with `{"error": …}`, and `GET /` lists the endpoints.

```sh
domq serve 8808 &
curl -s 'localhost:8808/markdown?main=true&preset=llm' --data-binary @post.html
curl -s localhost:8808/extract -H 'Content-Type: application/json' \
  -d '{"html": "<h1>Hi</h1>", "fields": {"title": "h1"}}'
```

Both take the options of `domq mcp` (`--allow-read`, `--max-*`) and follow
the same rules:

- **Localhost by default.** A bare port binds `127.0.0.1`; listening on any
  other address needs `HOST:PORT` and prints a warning. There is no
  authentication and no TLS: to expose it, put it behind a proxy that has
  both.
- **No DNS rebinding.** A request whose `Origin` is not a localhost page is
  refused with `403`, as the MCP spec requires; on a loopback address so is
  one for another `Host` name. Local web clients (such as the MCP Inspector
  at `http://localhost:6274`) get CORS headers.
- **Bounded.** A request body may be six times `--max-input-bytes` plus
  1 MiB (`413` above), the request head 64 KiB (`431`), and a request must
  arrive within 30 seconds (`408`); 64 connections are served at once
  (`503` beyond).

## Protocol

The server speaks MCP **2026-07-28** (per-request `_meta`, `server/discover`,
no handshake) and the handshake-based revisions **2025-11-25**, 2025-06-18,
2025-03-26 and 2024-11-05, on the same connection. JSON results are returned
as `structuredContent` with an `outputSchema`, and as text for clients that
only read text. It has no dependencies: the CLI carries its own small JSON
parser.

To query an element named `<mcp>` from the shell, write `domq -- mcp`.
