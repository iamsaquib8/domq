# Command line

`domq` reads HTML from stdin (or `-f FILE`) and prints what a CSS selector
matches. Its flags are compatible with [`htmlq`](migrating/htmlq.md), with
Markdown, JSON Lines, CSV, field extraction, reader mode, links, metadata,
encoding detection, a linter and an MCP server on top.

```sh
curl -s https://example.com | domq 'a' -a href
domq -f page.html -t 'article h2'
curl -sL https://example.com/post | domq --main --markdown
domq '.card' -e name=h2 -e url=a@href --jsonl < list.html
domq --csv -1 < report.html > report.csv
domq lint index.html docs/*.html
claude mcp add domq -- domq mcp
```

This page is the output of `domq --help`, `domq lint --help` and
`domq mcp --help`.

## `domq`

```text
domq — query HTML with CSS selectors

USAGE:
    domq [OPTIONS] [SELECTOR]...
    domq [OPTIONS] [SELECTOR]... -f FILE -f FILE...
    domq lint [OPTIONS] [FILE]...    (see 'domq lint --help')
    domq diff [OPTIONS] A B          Compare two documents (see 'domq diff --help')
    domq llms-txt [OPTIONS] DIR      llms.txt for a site (see 'domq llms-txt --help')
    domq mcp                         MCP server for AI agents (see 'domq mcp --help')
    domq serve [ADDR]                The same tools as a REST API over HTTP
    domq completions SHELL           Shell completions: bash, zsh, fish or powershell
    domq man                         Print the man page (roff)

    Reads HTML from stdin (or --filename) and prints every element matching
    SELECTOR. Several SELECTOR arguments are joined with spaces. With no
    selector, the whole document is used.

EXAMPLES:
    curl -s https://example.com | domq 'a' -a href
    domq -f page.html -t 'article h2'
    curl -sL https://example.com/post | domq --main --markdown
    domq -e title=h1 -e price=.price -e 'tags=.tag[]' < product.html
    domq '.card' -e name=h2 -e url=a@href --jsonl < list.html
    domq --main --chunks --max-chars 1500 < post.html
    domq --csv -1 < report.html > report.csv
    domq -c 'img:not([alt])' < page.html
    domq lint index.html docs/*.html
    domq -t h1 -f a.html -f b.html

OUTPUT (default: matching elements as HTML, one per line; -t, -m, -j, --jsonl,
--csv and -c each pick the format, so give at most one):
    -a, --attribute <NAME>      Print this attribute of each match (skips matches
                                without it). With no selector, searches all elements.
    -t, --text                  Print readable text of each match
    -m, --markdown              Print each match as Markdown
    -j, --json                  Print matches as a JSON array (document JSON with
                                no selector)
        --jsonl                 Print one JSON value per line (JSON Lines)
        --csv                   Print matched <table>s as CSV (default selector:
                                table), separated by a blank line
    -c, --count                 Print the number of matches
    -p, --pretty                Pretty-print HTML output
    -1, --first                 Only use the first match
    -w, --ignore-whitespace     Skip matches whose output is empty or whitespace
                                (with --links, links without text)
        --exit-status           Exit 1 when nothing matches (with -e, when no
                                field has a value: every one is null or [])
        --wrap <N>              Wrap -t/--text and -m/--markdown lines at N
                                columns (0: no wrapping); <pre> text, code,
                                headings and tables are kept
        --align-tables          Lay tables out as aligned columns in
                                -t/--text output, not tab-separated cells
        --markdown-links <STYLE>
                                Link style for -m/--markdown: inline (default),
                                reference or footer
        --markdown-images <STYLE>
                                Image style for -m/--markdown: keep (default),
                                alt or drop
        --markdown-drop-data-uris
                                Strip data: URIs in Markdown links and images
        --markdown-headings <STYLE>
                                Heading style for -m/--markdown: atx (# Title,
                                default) or setext (Title over ===, levels 1-2)
        --markdown-bullet <STYLE>
                                List bullet for -m/--markdown: dash (-, default),
                                star (*) or plus (+)
        --markdown-emphasis <STYLE>
                                Emphasis for -m/--markdown: star (*em*,
                                **strong**, default) or underscore (_em_)
        --markdown-fence <STYLE>
                                Code block fence for -m/--markdown: backtick
                                (default) or tilde (~~~)
        --markdown-keep <TAGS>  Write these elements as raw HTML in Markdown
                                (comma-separated tag names; repeatable)
        --markdown-skip <TAGS>  Leave these elements out of Markdown, with their
                                content (comma-separated tag names; repeatable)
        --frontmatter           Start the Markdown with the page's metadata as
                                YAML frontmatter (title, canonical, author,
                                published, description, ..., word_count)
        --llm                   Markdown for a prompt: no empty, in-page or
                                redundant links, tracking parameters, SVG or
                                data: URIs; images as their alt text
        --tokens                Print an estimate of the output's size in LLM
                                tokens instead (about 4 characters a token)

EXTRACT:
    -e, --extract <NAME=SPEC>   Print a JSON object with a NAME key (repeat it);
                                SPEC is SELECTOR (text of the first match) or
                                SELECTOR@ATTR (its attribute); end it with []
                                for an array of all matches. An empty SELECTOR
                                is the scope element itself. With a SELECTOR
                                argument, prints one object per match of it, as
                                a JSON array (or JSON Lines with --jsonl).
        --links                 Print every link as URL<TAB>text (JSON objects
                                with --json / --jsonl); a SELECTOR keeps the
                                links inside its matches
        --region <REGION>       With --links, only the links in one part of the
                                page: content, navigation, header, footer,
                                sidebar, pagination or other
        --meta                  Print the page metadata (title, description,
                                canonical, OpenGraph, JSON-LD, ...) as JSON
        --article               Print reader mode's article as JSON: title,
                                byline, published, excerpt, lang, word count,
                                reading time, a 0-1 confidence with its
                                reasons, and the main content as Markdown
                                (null when there is nothing to read)
        --outline               Print a semantic outline of landmarks, headings,
                                controls and forms (with --json / --jsonl)
        --forms                 Print each form as JSON Lines (an array with
                                --json): action, method, enctype, fields (name,
                                type, label, value, options) and submit
                                buttons; a SELECTOR keeps the forms inside its
                                matches
        --fingerprint           Print a 64-bit simhash of the main content's
                                text as 16 hex digits, to find near duplicates
                                (few bits apart); a SELECTOR: one per match
        --chunks                Print the Markdown in chunks for RAG: JSON Lines
                                of {context, heading_path, markdown,
                                estimated_tokens} (an array with --json); a
                                SELECTOR chunks each match
        --max-chars <N>         Target chunk size, in characters (default 2000;
                                a longer single line stays intact)

DOCUMENT:
    -r, --remove-nodes <SEL>    Remove nodes matching SEL before selecting
                                (repeatable)
        --main                  Keep only the main content (the article, without
                                navigation, sidebars and footer); on a page with
                                nothing to read, nothing matches
        --min-confidence <SCORE>
                                With --main or --article, exit 1 when reader
                                mode's confidence that the page is an article
                                is below SCORE (0 to 1; 0.5 is a good start)
    -b, --base <URL>            Resolve relative href/src/... URLs against URL
    -B, --detect-base           Use the document's <base href>, itself resolved
                                against --base (falls back to --base)
        --strip-tracking        Remove tracking parameters (utm_*, gclid,
                                fbclid, ...) from every URL

INPUT / OUTPUT:
    -f, --filename <FILE>       Read from FILE instead of stdin ('-' = stdin);
                                repeat it to read several files (see below)
        --no-filename           With several files, print each one's output
                                as is, one after another (no FILE: or "file")
    -o, --output <FILE>         Write to FILE instead of stdout
        --encoding <LABEL>      Decode the input as LABEL: utf-8, utf-16le,
                                utf-16be or windows-1252 (default: detected from
                                a BOM, then <meta charset>, then UTF-8 validity,
                                falling back to windows-1252)

    -h, --help                  Print this help
    -V, --version               Print the version

Several files: each output line starts with FILE: (so -c prints FILE:N),
--jsonl adds a "file" field, --json prints [{"file": FILE, "matches": ...}],
and --csv adds a first column with FILE. -1 applies to each file, and
--exit-status to all of them. An unreadable file is reported and skipped (exit
code 1).

Selectors: type, .class, #id, [attr op value], descendant/child/sibling
combinators, :nth-child(), :not(), :is(), :has(), :contains("text"), and more.
In --extract SPECs only the last @NAME and a trailing [] are special; write \@
for a literal @ in a selector.

Exit codes: 0 success (also when nothing matches, unless --exit-status is set),
1 invalid selector, I/O error or no matches with --exit-status, 2 bad usage.
Docs: https://github.com/iamsaquib8/domq
```

## `domq lint`

See also [Lint HTML in CI](cookbook/lint.md).

```text
domq lint — check HTML for common accessibility and markup problems

USAGE:
    domq lint [OPTIONS] [FILE]...

    Checks each FILE (stdin when none are given, or for '-') and prints one
    line per finding, in document order:

        FILE:LINE:COLUMN: LEVEL: MESSAGE [RULE]

    A directory stands for its .html and .htm files at any depth. A quoted
    pattern is expanded by domq itself, the same in every shell: * and ?
    match within a name, ** any number of directories
    ('public/**/*.html'). Both skip names that start with a dot (unless the
    pattern does) and go in sorted order.

    When anything was reported, a summary follows on stderr:

        2 errors, 1 warning, 0 notes in 4 files

RULES:
    img-alt             error    <img> without alt (alt="" marks a decorative
                                 image; aria-label, title or role=presentation
                                 also count)
    empty-link          error    <a href> / <area href> without text,
                                 aria-label, title or image alt
    empty-button        error    <button> / <input type=button> without a name
    duplicate-id        error    an id that is already used (reported where it
                                 repeats, naming the first use)
    missing-id-ref      error    aria-labelledby, aria-describedby or <label
                                 for> naming an id that no element has
    html-lang           error    <html> without lang, or with one that is no
                                 language tag (en, en-US)
    missing-title       error    a document (with <html>, <head> or a doctype)
                                 without a <title>, or with an empty one
    form-label          error    <input> / <select> / <textarea> without a
                                 <label>, aria-label, aria-labelledby, title
                                 or placeholder (hidden, submit, reset, button
                                 and image inputs need none)
    iframe-title        error    <iframe> / <frame> without a title,
                                 aria-label or aria-labelledby
    nested-interactive  error    a link, button, form control or element with
                                 tabindex inside <a href> or <button>
    invalid-role        error    a role with no valid ARIA role (abstract roles
                                 such as widget do not count)
    invalid-aria-attr   error    an aria-* attribute that ARIA does not define
                                 (aria-labeledby)
    broken-link         error    a relative href, src, srcset, poster or data
                                 URL to a file that does not exist (in FILEs,
                                 not stdin: see LINKS)
    heading-order       warning  a skipped heading level (<h4> after <h2>)
    missing-anchor      warning  an in-page link (href="#x") to no id or <a
                                 name> (#, #top, #/routes and pages with a
                                 <base href> are not checked)
    positive-tabindex   warning  a tabindex above 0, which reorders the focus
    table-header        warning  a <table> of 2+ rows and 2+ columns without
                                 <th> (role=presentation marks a layout table)
    deprecated-element  warning  an obsolete element: <center>, <font>,
                                 <marquee>, <frame>, <tt>, <strike>, ...
    unclosed-element    warning  an element whose end tag HTML requires was
                                 closed by another tag, or never closed
    mismatched-end-tag  warning  an end tag that also closed such elements
                                 (<b><i>x</b>)
    stray-end-tag, unterminated-tag, unterminated-comment, unterminated-cdata,
    unexpected-eof, bogus-comment, unexpected-equals-sign, parse-error
                        warning  other markup the parser had to recover from
    implicitly-closed   note     an omitted optional end tag (</li>, </p>,
                                 </td>, ...): valid HTML
    unknown-entity      note     an &name; or &#... that is no character
                                 reference, left as written
    missing-semicolon   note     a character reference without its ';', decoded
                                 anyway (&copy 2026; also a bare & in a URL
                                 in text: ?a=1&copy=2 reads as ?a=1©=2)
    img-dimensions      note     <img> without width and height (attributes or
                                 inline style): the page shifts as it loads
    button-type         note     <button> without type in a form: it submits
                                 the form
    target-blank        note     target=_blank to an http(s) URL without
                                 rel=noopener or noreferrer (only older
                                 browsers need it), or with rel=opener
    unused-suppression  note     a domq-disable comment that suppresses
                                 nothing, or names an unknown rule

    Content in a hidden, aria-hidden=true or inline display: none element
    needs no name, alt, label, title or size and is not part of the heading
    order; <template> content has its own ids and heading order (references
    may still point into or out of it). An aria-labelledby names an element
    only when one of its ids exists. html-lang and missing-title only check
    documents, not fragments.

LINKS:
    In a FILE (not stdin), each relative URL in href, src, srcset, poster
    and data is resolved against the file's directory (or its <base href>)
    and must name a file that exists, as a static host serves it: without
    its ?query and #fragment, with %XX escapes decoded, a directory (or a
    URL ending in /) standing for its index.html, and NAME for NAME.html
    too. URLs starting with / are checked with --root DIR, the directory the
    site is served from. A #fragment into another page must name an id or
    <a name> in it (missing-anchor). URLs with a scheme (https:, mailto:),
    //host URLs, template placeholders ({{ }}, {% %}, ${ }) and pages whose
    <base href> has a scheme are not checked; the network never is.

SUPPRESSIONS:
    An HTML comment turns rules off in part of a file, to keep a known
    finding without turning its rule off everywhere:

        <!-- domq-disable-next-line img-alt -->     on the next line
        <!-- domq-disable img-alt, empty-link -->   from here on, up to
        <!-- domq-enable img-alt -->                this (or the end of file)

    Without rule names they cover every rule, and a reason may follow a
    '--' (<!-- domq-disable heading-order -- the CMS writes these -->). A
    finding is where its element starts. A domq-disable that suppresses
    nothing, or names an unknown rule, is an unused-suppression note.

CONFIGURATION:
    Rule levels can come from a .domqlint file: the one named by --config,
    else the first found in the current directory and then its parents
    (--no-config reads none). Each line sets one rule's level to off, note,
    warning or error; # starts a comment:

        # .domqlint
        heading-order = off
        img-dimensions = error

    The command line's --allow and --deny override the file (the last word
    on a rule wins); inline suppressions then drop single findings, at any
    level. An unknown rule or level in the file is an error (exit 2).

OPTIONS:
        --format <FORMAT>       Output format: text (default), json or sarif.
                                json: one JSON array of {file, line, column,
                                level, rule, message}; sarif: a SARIF 2.1.0 log,
                                for GitHub code scanning (upload-sarif)
    -q, --quiet                 Do not print notes
        --allow <RULE>          Do not report RULE (repeatable; or a comma-
                                separated list of rules)
        --deny <RULE>           Report RULE as an error, so that it fails the
                                run (repeatable; or a comma-separated list);
                                the last --allow or --deny of a rule wins
        --config <FILE>         Read rule levels from FILE, not the nearest
                                .domqlint (see CONFIGURATION)
        --no-config             Do not read a .domqlint file
        --root <DIR>            Check links that start with / against DIR,
                                the directory the site is served from (see
                                LINKS)
        --summary               Print the summary in every format, also when
                                nothing is found
        --encoding <LABEL>      Decode the input as LABEL (see 'domq --help')
    -h, --help                  Print this help

EXIT CODES:
    0  no errors or warnings (notes do not count)
    1  errors or warnings found (after .domqlint, --allow and --deny)
    2  bad usage, a bad .domqlint, a FILE could not be read, or a directory
       or pattern has no files (the other FILEs are still checked)
```

## `domq diff`

```text
domq diff — compare two HTML documents by their structure

USAGE:
    domq diff [OPTIONS] A B

    Compares A and B element by element and prints what changed, each with
    a CSS path to where it is. Markup that reads the same is not a change:
    attribute order, the order of class names, whitespace in text (except in
    <pre> and <textarea>), comments and the doctype. Either file may be '-'
    for stdin.

    After a header naming the files, each change is a hunk: its line in A
    (-) and B (+), its path (in B, or in A for a removal) and what changed,
    then the old lines (-) and the new ones (+):

            @@ -4 +4 @@ main > h1: text
            - Hello
            + Hello, world
            @@ -6 +6 @@ main > p:nth-of-type(2): attributes
            - class="intro"
            + class="lead"
            @@ +9 @@ main > ul > li:nth-of-type(3): added
            + <li>three</li>

    A changed element is paired with its old self by tag name, in order; an
    element moved elsewhere is removed in one place and added in another.

OPTIONS:
    -j, --json                  Print the changes as a JSON array (of {change,
                                path, line_a, line_b, ...} objects: change is
                                text, comment, attribute, added or removed;
                                the first three have old and new, an
                                attribute its name, the last two html)
    -q, --brief                 Only say whether the documents differ
        --comments              Compare comments too
        --encoding <LABEL>      Decode the input as LABEL (see 'domq --help')
    -h, --help                  Print this help

EXIT CODES:
    0  the documents are the same
    1  they differ
    2  bad usage, or a file could not be read
```

## `domq llms-txt`

See also [llms.txt for a docs site](cookbook/llms-txt.md).

```text
domq llms-txt — write llms.txt and llms-full.txt for a built static site

USAGE:
    domq llms-txt [OPTIONS] DIR [PAGE]...

    Reads the HTML pages of a site that is already built (DIR, such as
    public/, build/ or site/) and writes two files for AI agents, following
    the llms.txt proposal (https://llmstxt.org): llms.txt, an index of the
    pages with a one-line summary each, and llms-full.txt, the main content
    of every page as Markdown. Nothing is fetched.

    Each page is listed by its <title> (less the site name the titles
    share), its meta description and its URL: its path in DIR without
    index.html, after --base-url. A top-level directory with several pages
    is a section of its own; the other pages go under Pages. Left out: 404
    pages, redirects, pages marked noindex and pages with nothing to read.

    PAGE arguments (files, directories or quoted patterns such as 'docs/**',
    relative to DIR) choose the pages and their order. By default every
    .html file under DIR is read, in the order of their URLs.

OPTIONS:
    -b, --base-url <URL>        The URL DIR is served at (default: links start
                                with /)
    -o, --output <DIR>          Write the files to DIR instead (default: the
                                site's DIR, so they are served from its root)
        --title <TEXT>          The site's name, for the heading (default: its
                                og:site_name, or the name its titles share)
        --description <TEXT>    The summary under it (default: the home
                                page's meta description)
        --exclude <PATTERN>     Leave out the pages under PATTERN, such as
                                'blog/tags' (repeatable)
        --optional <PATTERN>    List the pages under PATTERN in the Optional
                                section, which agents may skip (repeatable)
    -h, --help                  Print this help

EXIT CODES:
    0  both files written
    1  written, but some pages could not be read
    2  bad usage, no pages to list, or the files could not be written
```

## `domq mcp`

See also [AI agents (MCP)](mcp.md).

```text
domq mcp — an MCP server for AI agents, over stdio or HTTP

USAGE:
    domq mcp [OPTIONS]
    domq mcp --http ADDR [OPTIONS]

    Speaks the Model Context Protocol on stdin/stdout (or, with --http, over
    Streamable HTTP at http://ADDR/mcp), so an agent can parse
    and query HTML it already has: the tools take the HTML as an argument (or,
    with --allow-read, the path of a file under DIR) and never fetch URLs.
    Supports protocol 2026-07-28 and the handshake-based revisions 2025-11-25
    back to 2024-11-05.

TOOLS (all read-only):
    markdown    the page (or each match of a selector) as Markdown
    text        readable text
    select      elements matching a CSS selector: tag, attributes, text
    extract     named fields as JSON, one object per item (like -e)
    chunks      Markdown chunks with heading paths, for RAG
    links       links with resolved URLs and text
    metadata    title, description, OpenGraph, JSON-LD, feeds, ...
    tables      tables as rows of cells
    outline     landmarks, headings and controls, with selectors to act on
    forms       forms: action, method, fields with labels and values, buttons
    lint        accessibility and markup problems, with positions

    markdown and chunks also take links (inline, reference, footer), images
    (keep, alt, drop), drop_data_uris, skip_tags and keep_tags (lists of tag
    names), like the --markdown-* flags. Chunks always write links inline:
    each chunk must stand alone. Both take preset
    "llm", like --llm, and report estimated_tokens (like --tokens) in their
    structured result. markdown takes frontmatter too, like --frontmatter.

LIMITS:
    One page or one result cannot exhaust the server or flood the model's
    context. A page over the parse budget (--max-nodes, --max-depth) is read
    as far as it fits, and the result says so: a note for the model and
    input_truncated in its structured result. Long results come in pages:
    markdown and text return at most max_chars characters (default 40000)
    from offset, with truncated and next_offset; select, links, chunks,
    outline, tables, extract and lint return at most limit items, with count
    and next_cursor (pass it back as cursor for the next page).

OPTIONS:
        --http <ADDR>           Serve over Streamable HTTP at http://ADDR/mcp
                                instead of stdio. ADDR is PORT (on 127.0.0.1)
                                or HOST:PORT; see 'domq serve --help' for the
                                safety rules
        --allow-read <DIR>      Let tools read a page from a file under DIR,
                                given as path instead of html (repeatable; off
                                by default). Paths with '..', and symlinks out
                                of DIR, are refused
        --max-input-bytes <SIZE>
                                Refuse pages (and files) larger than SIZE
                                (default 10M; K, M and G count in 1024s)
        --max-nodes <N>         Parse at most N nodes of a page (default
                                1000000)
        --max-depth <N>         Nest a page's elements at most N deep (default
                                512); deeper ones are left out with their
                                content
        --max-output-bytes <SIZE>
                                Refuse results larger than SIZE (default 1M);
                                the model is told to ask for less
    -h, --help                  Print this help

SETUP:
    Claude Code:   claude mcp add domq -- domq mcp
    Codex CLI:     codex mcp add domq -- domq mcp
    JSON config (Claude Desktop, Cursor, VS Code, Windsurf, ...):
        { "mcpServers": { "domq": { "command": "domq", "args": ["mcp"] } } }
    Over HTTP:     domq mcp --http 8808, then connect the client to
                   http://127.0.0.1:8808/mcp

    To query an element named <mcp>, write 'domq -- mcp'.
```

## `domq serve`

See also [AI agents (MCP)](mcp.md#over-http).

```text
domq serve — the MCP tools as a small REST API over HTTP

USAGE:
    domq serve [OPTIONS] [ADDR]

    Listens on ADDR (default 127.0.0.1:8808; PORT alone means 127.0.0.1:PORT)
    and answers POST /TOOL for each tool of 'domq mcp': markdown, text,
    select, extract, chunks, links, forms, metadata, tables, outline and
    lint. The arguments are the tool's (see 'domq mcp --help'), as a JSON
    object body, or as query parameters with the HTML itself as the body.
    The result is the tool's JSON; a mistake is a 400 with
    {"error": MESSAGE}. GET / lists the endpoints. It never fetches
    URLs: send the HTML.

EXAMPLES:
    domq serve 8808 &
    curl -s localhost:8808/markdown?main=true --data-binary @post.html
    curl -s localhost:8808/extract -H 'Content-Type: application/json' \
        -d '{"html": "<h1>Hi</h1>", "fields": {"title": "h1"}}'

SAFETY:
    There is no authentication and no TLS. It binds to 127.0.0.1 unless ADDR
    names another host; anyone who can reach that address can use the tools
    (and read the files --allow-read allows). Requests from web pages are
    refused unless their Origin is localhost, and on a loopback address so
    are requests for another Host name (DNS rebinding). Requests are limited
    in size (six times --max-input-bytes) and time (30 seconds), and at most
    64 connections are served at once. 'domq mcp --http' follows the same
    rules.

OPTIONS:
        --allow-read <DIR>      Let tools read a page from a file under DIR,
                                given as path instead of html (repeatable; off
                                by default)
        --max-input-bytes <SIZE>
                                Refuse pages (and files) larger than SIZE
                                (default 10M)
        --max-nodes <N>         Parse at most N nodes of a page (default
                                1000000)
        --max-depth <N>         Nest a page's elements at most N deep (default
                                512)
        --max-output-bytes <SIZE>
                                Refuse results larger than SIZE (default 1M)
    -h, --help                  Print this help
```
