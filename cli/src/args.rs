//! Hand-rolled argument parsing (no `clap`: the CLI stays zero-dependency).
//!
//! Flags mirror `htmlq` where they overlap, so `domq` works as a drop-in
//! replacement in existing scripts.

use std::ffi::OsString;
use std::fmt;

use crate::extract::Field;
use crate::lint::Level;

pub const HELP: &str = "\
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
                                as is, one after another (no FILE: or \"file\")
    -o, --output <FILE>         Write to FILE instead of stdout
        --encoding <LABEL>      Decode the input as LABEL: utf-8, utf-16le,
                                utf-16be or windows-1252 (default: detected from
                                a BOM, then <meta charset>, then UTF-8 validity,
                                falling back to windows-1252)

    -h, --help                  Print this help
    -V, --version               Print the version

Several files: each output line starts with FILE: (so -c prints FILE:N),
--jsonl adds a \"file\" field, --json prints [{\"file\": FILE, \"matches\": ...}],
and --csv adds a first column with FILE. -1 applies to each file, and
--exit-status to all of them. An unreadable file is reported and skipped (exit
code 1).

Selectors: type, .class, #id, [attr op value], descendant/child/sibling
combinators, :nth-child(), :not(), :is(), :has(), :contains(\"text\"), and more.
In --extract SPECs only the last @NAME and a trailing [] are special; write \\@
for a literal @ in a selector.

Exit codes: 0 success (also when nothing matches, unless --exit-status is set),
1 invalid selector, I/O error or no matches with --exit-status, 2 bad usage.
Docs: https://github.com/iamsaquib8/domq
";

pub const MCP_HELP: &str = "\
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
    \"llm\", like --llm, and report estimated_tokens (like --tokens) in their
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
        { \"mcpServers\": { \"domq\": { \"command\": \"domq\", \"args\": [\"mcp\"] } } }
    Over HTTP:     domq mcp --http 8808, then connect the client to
                   http://127.0.0.1:8808/mcp

    To query an element named <mcp>, write 'domq -- mcp'.
";

pub const DIFF_HELP: &str = "\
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
            - class=\"intro\"
            + class=\"lead\"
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
";

pub const LLMS_HELP: &str = "\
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
";

pub const SERVE_HELP: &str = "\
domq serve — the MCP tools as a small REST API over HTTP

USAGE:
    domq serve [OPTIONS] [ADDR]

    Listens on ADDR (default 127.0.0.1:8808; PORT alone means 127.0.0.1:PORT)
    and answers POST /TOOL for each tool of 'domq mcp': markdown, text,
    select, extract, chunks, links, forms, metadata, tables, outline and
    lint. The arguments are the tool's (see 'domq mcp --help'), as a JSON
    object body, or as query parameters with the HTML itself as the body.
    The result is the tool's JSON; a mistake is a 400 with
    {\"error\": MESSAGE}. GET / lists the endpoints. It never fetches
    URLs: send the HTML.

EXAMPLES:
    domq serve 8808 &
    curl -s localhost:8808/markdown?main=true --data-binary @post.html
    curl -s localhost:8808/extract -H 'Content-Type: application/json' \\
        -d '{\"html\": \"<h1>Hi</h1>\", \"fields\": {\"title\": \"h1\"}}'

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
";

pub const LINT_HELP: &str = "\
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
    img-alt             error    <img> without alt (alt=\"\" marks a decorative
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
    missing-anchor      warning  an in-page link (href=\"#x\") to no id or <a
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
";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Html,
    Text,
    Markdown,
    Json,
    Jsonl,
    Csv,
    Count,
}

impl Mode {
    fn flag(self) -> &'static str {
        match self {
            Mode::Html => "HTML output",
            Mode::Text => "--text",
            Mode::Markdown => "--markdown",
            Mode::Json => "--json",
            Mode::Jsonl => "--jsonl",
            Mode::Csv => "--csv",
            Mode::Count => "--count",
        }
    }
}

#[derive(Debug, Default)]
pub struct Options {
    pub selector: String,
    pub mode: Mode,
    pub attribute: Option<String>,
    pub pretty: bool,
    pub first: bool,
    pub ignore_whitespace: bool,
    pub exit_status: bool,
    pub extract: Vec<Field>,
    pub links: bool,
    /// `--region`: keep the links in this region (see `domq::LinkRegion`).
    pub region: Option<String>,
    pub meta: bool,
    pub article: bool,
    pub outline: bool,
    pub forms: bool,
    pub fingerprint: bool,
    pub chunks: bool,
    /// `--max-chars`: the largest chunk.
    pub max_chars: Option<usize>,
    pub remove: Vec<String>,
    pub main: bool,
    /// `--min-confidence`: exit 1 below this reader-mode confidence.
    pub min_confidence: Option<f64>,
    pub base: Option<String>,
    pub detect_base: bool,
    /// `--strip-tracking`: remove `utm_*`, `gclid`, … from every URL.
    pub strip_tracking: bool,
    /// The files to read, in order; empty = stdin.
    pub inputs: Vec<String>,
    pub no_filename: bool,
    pub output: Option<String>,
    pub encoding: Option<String>,
    pub markdown_links: Option<String>,
    pub markdown_images: Option<String>,
    pub markdown_drop_data_uris: bool,
    pub markdown_headings: Option<domq::HeadingStyle>,
    /// `--markdown-bullet`, `--markdown-emphasis`, `--markdown-fence`: the
    /// character.
    pub markdown_bullet: Option<char>,
    pub markdown_emphasis: Option<char>,
    pub markdown_fence: Option<char>,
    /// `--markdown-keep` and `--markdown-skip`: tag names.
    pub markdown_keep: Vec<String>,
    pub markdown_skip: Vec<String>,
    /// The subcommand the first argument looks like a misspelling of (it is
    /// read as a selector), to suggest when that leaves nothing to read.
    pub command_typo: Option<&'static str>,
    pub frontmatter: bool,
    pub llm: bool,
    pub tokens: bool,
    /// `--wrap`: the width to wrap text at (0: none).
    pub wrap: Option<usize>,
    pub align_tables: bool,
}

impl Options {
    /// Build [`domq::TextOptions`] from CLI flags.
    pub fn text_options(&self) -> domq::TextOptions {
        domq::TextOptions::new()
            .wrap(self.wrap.unwrap_or(0))
            .aligned_tables(self.align_tables)
    }

    /// Build [`domq::MarkdownOptions`] from CLI flags.
    pub fn markdown_options(&self) -> domq::MarkdownOptions {
        let mut mo = if self.llm {
            domq::MarkdownOptions::llm()
        } else {
            domq::MarkdownOptions::default()
        };
        if let Some(links) = &self.markdown_links {
            mo.link_style = match links.as_str() {
                "reference" => domq::LinkStyle::Reference,
                "footer" => domq::LinkStyle::Footer,
                _ => domq::LinkStyle::Inline,
            };
        }
        if let Some(images) = &self.markdown_images {
            mo.image_style = match images.as_str() {
                "alt" => domq::ImageStyle::AltOnly,
                "drop" => domq::ImageStyle::Drop,
                _ => domq::ImageStyle::Keep,
            };
        }
        mo.drop_data_uris |= self.markdown_drop_data_uris;
        if let Some(style) = self.markdown_headings {
            mo.heading_style = style;
        }
        if let Some(c) = self.markdown_bullet {
            mo.bullet = c;
        }
        if let Some(c) = self.markdown_emphasis {
            mo.emphasis = c;
        }
        if let Some(c) = self.markdown_fence {
            mo.fence = c;
        }
        mo.keep_tags.clone_from(&self.markdown_keep);
        mo.skip_tags.clone_from(&self.markdown_skip);
        mo.wrap = self.wrap.filter(|&w| w > 0);
        if let Some(base) = &self.base {
            mo.base_url = Some(base.clone());
        }
        mo
    }
}

/// `domq lint` report formats.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LintFormat {
    #[default]
    Text,
    Json,
    /// SARIF 2.1.0, for GitHub code scanning and other tools.
    Sarif,
}

/// `domq diff` options.
#[derive(Debug, Default)]
pub struct DiffOptions {
    /// The two documents: paths, or `-` for stdin (one of them).
    pub a: String,
    pub b: String,
    pub json: bool,
    /// Only say whether they differ.
    pub brief: bool,
    /// Compare comments too.
    pub comments: bool,
    pub encoding: Option<String>,
}

/// `domq llms-txt` options.
#[derive(Debug, Default)]
pub struct LlmsOptions {
    /// The built site.
    pub dir: String,
    /// The pages and their order, relative to `dir`; empty = all of them.
    pub pages: Vec<String>,
    pub base_url: Option<String>,
    /// Where to write the files; `None` = `dir`.
    pub output: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub exclude: Vec<String>,
    pub optional: Vec<String>,
}

/// `domq lint` options.
#[derive(Debug, Default)]
pub struct LintOptions {
    /// Files to check; empty = stdin.
    pub files: Vec<String>,
    pub format: LintFormat,
    /// Leave out notes.
    pub quiet: bool,
    /// Rule levels from `--allow` (`None`: not reported) and `--deny`
    /// (`Some(Level::Error)`), in order: the last one for a rule wins.
    pub levels: Vec<(&'static str, Option<Level>)>,
    /// Print the summary line in every format, also when nothing is found.
    pub summary: bool,
    pub encoding: Option<String>,
    /// `--config`: the file to read rule levels from, instead of the nearest
    /// `.domqlint`.
    pub config: Option<String>,
    /// `--no-config`: read no `.domqlint`.
    pub no_config: bool,
    /// `--root`: the directory links starting with `/` resolve against.
    pub root: Option<String>,
}

/// `domq mcp`'s options: the limits that keep one page or one result from
/// exhausting the server or flooding the model's context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOptions {
    /// Where to listen for HTTP (`domq mcp --http`, `domq serve ADDR`);
    /// `None`: stdio.
    pub http: Option<String>,
    /// The directories tools may read pages from (`--allow-read`),
    /// canonicalized; none by default.
    pub allow_read: Vec<std::path::PathBuf>,
    /// The largest page a tool takes, in bytes.
    pub max_input_bytes: usize,
    /// The node budget each page is parsed within.
    pub max_nodes: usize,
    /// How deep a page's elements may nest.
    pub max_depth: usize,
    /// The largest tool result, in bytes.
    pub max_output_bytes: usize,
}

impl Default for McpOptions {
    fn default() -> Self {
        McpOptions {
            http: None,
            allow_read: Vec::new(),
            max_input_bytes: 10 << 20,
            max_nodes: 1_000_000,
            max_depth: 512,
            max_output_bytes: 1 << 20,
        }
    }
}

#[derive(Debug)]
pub enum Command {
    Run(Box<Options>),
    Lint(LintOptions),
    Diff(DiffOptions),
    LlmsTxt(LlmsOptions),
    Mcp(McpOptions),
    /// `domq serve`: the tools as a REST API; `http` is always set.
    Serve(McpOptions),
    Completions(Shell),
    Man,
    Help,
    LintHelp,
    DiffHelp,
    LlmsHelp,
    McpHelp,
    ServeHelp,
    Version,
}

impl Command {
    /// Whether the command reads its input from stdin without having been
    /// told to: no input file was named (an explicit `-` asks for stdin).
    /// `domq mcp` speaks its protocol on stdin, so it is not "input" here.
    pub fn reads_stdin_implicitly(&self) -> bool {
        match self {
            Command::Run(opts) => opts.inputs.is_empty(),
            Command::Lint(opts) => opts.files.is_empty(),
            _ => false,
        }
    }
}

/// When `cmd` would wait for input on an interactive terminal, the usage
/// hint to print instead (a bare `domq p` would otherwise sit there, silent,
/// until Ctrl-D).
pub fn terminal_input_hint(cmd: &Command, stdin_is_terminal: bool) -> Option<ArgError> {
    if !stdin_is_terminal || !cmd.reads_stdin_implicitly() {
        return None;
    }
    let typo = match cmd {
        Command::Lint(_) => {
            return Some(ArgError::lint(
                "no input: name the files to check or pipe HTML in ('-' reads the terminal)".into(),
            ));
        }
        Command::Run(opts) => opts.command_typo,
        _ => None,
    };
    let hint = match typo {
        Some(cmd) => format!("; did you mean 'domq {cmd}'?"),
        None => String::new(),
    };
    Some(ArgError::new(format!(
        "no input: pipe HTML in or use -f FILE ('-f -' reads the terminal){hint}"
    )))
}

#[derive(Debug, PartialEq, Eq)]
pub struct ArgError {
    message: String,
    /// The help command to point at.
    pub help: &'static str,
}

impl ArgError {
    fn new(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq --help",
        }
    }

    fn lint(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq lint --help",
        }
    }

    fn diff(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq diff --help",
        }
    }

    fn llms(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq llms-txt --help",
        }
    }

    fn mcp(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq mcp --help",
        }
    }

    fn serve(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq serve --help",
        }
    }
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Parse command-line arguments (without the program name).
pub fn parse<I: IntoIterator<Item = OsString>>(args: I) -> Result<Command, ArgError> {
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match args.first().map(String::as_str) {
        Some("lint") => return parse_lint(args.into_iter().skip(1)),
        Some("diff") => return parse_diff(args.into_iter().skip(1)),
        Some("llms-txt") => return parse_llms(args.into_iter().skip(1)),
        Some("mcp") => return parse_server(args.into_iter().skip(1), false),
        Some("serve") => return parse_server(args.into_iter().skip(1), true),
        Some("completions") => return parse_completions(args.into_iter().skip(1)),
        Some("man") => return parse_man(args.into_iter().skip(1)),
        _ => {}
    }

    let mut opts = Options {
        command_typo: args.first().and_then(|first| subcommand_typo(first)),
        ..Options::default()
    };
    let mut selector: Vec<String> = Vec::new();
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        if arg == "--" {
            selector.extend(args.by_ref());
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let flag = Flag::from_long(name).ok_or_else(|| unknown_long(name))?;
            if flag.takes_value() {
                let value = match inline {
                    Some(v) => v,
                    None => args
                        .next()
                        .ok_or_else(|| ArgError::new(format!("option '--{name}' needs a value")))?,
                };
                apply_value(&mut opts, flag, value)?;
            } else if inline.is_some() {
                return Err(ArgError::new(format!("option '--{name}' takes no value")));
            } else if let Some(cmd) = apply_switch(&mut opts, flag)? {
                return Ok(cmd);
            }
        } else if arg.len() > 1 && arg.starts_with('-') {
            let word = arg.get(1..).unwrap_or("");
            // `-text` would read as `-t -e xt`, and `-output` as `-o utput`
            // (writing a file named `utput`): a documented long option with
            // one dash is a mistake, not a bundle (undocumented aliases such as
            // `file` are not intercepted so `-file` stays `-f ile`).
            if word.chars().count() > 1 && main_options().any(|o| o.long == word) {
                return Err(ArgError::new(format!(
                    "unknown option '{arg}' (did you mean '-{arg}'?)"
                )));
            }
            // One or more bundled short flags: `-tw`, `-ahref`, `-a href`.
            let chars = arg.char_indices().skip(1);
            for (i, c) in chars {
                let flag = Flag::from_short(c).ok_or_else(|| {
                    // `-jsno`: a misspelt long option with one dash.
                    let longs: Vec<&'static str> = main_options().map(|o| o.long).collect();
                    let hint = match closest(word, longs.iter().copied()) {
                        Some(long) => format!(" (did you mean '--{long}'?)"),
                        None => String::new(),
                    };
                    ArgError::new(format!("unknown option '-{c}'{hint}"))
                })?;
                if flag.takes_value() {
                    let rest = arg.get(i + c.len_utf8()..).unwrap_or("");
                    let value = if rest.is_empty() {
                        args.next()
                            .ok_or_else(|| ArgError::new(format!("option '-{c}' needs a value")))?
                    } else {
                        rest.to_string()
                    };
                    apply_value(&mut opts, flag, value)?;
                    break;
                } else if let Some(cmd) = apply_switch(&mut opts, flag)? {
                    return Ok(cmd);
                }
            }
        } else {
            selector.push(arg);
        }
    }

    opts.selector = selector.join(" ").trim().to_string();
    validate(&mut opts)?;
    Ok(Command::Run(Box::new(opts)))
}

/// Parse the arguments after `lint`.
fn parse_lint(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    let mut opts = LintOptions::default();
    while let Some(arg) = args.next() {
        if arg == "--" {
            opts.files.extend(args.by_ref());
            break;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |inline: Option<String>| {
            inline
                .or_else(|| args.next())
                .ok_or_else(|| ArgError::lint(format!("option '{name}' needs a value")))
        };
        match name {
            "-h" | "--help" => return Ok(Command::LintHelp),
            "-q" | "--quiet" if inline.is_none() => opts.quiet = true,
            "--summary" if inline.is_none() => opts.summary = true,
            "--allow" | "--deny" => {
                let level = (name == "--deny").then_some(Level::Error);
                for rule in value(inline)?.split(',').map(str::trim) {
                    let rule = crate::lint::rule(rule)
                        .ok_or_else(|| ArgError::lint(crate::lint::unknown_rule(rule)))?;
                    opts.levels.push((rule.name, level));
                }
            }
            "--config" => opts.config = Some(value(inline)?),
            "--no-config" if inline.is_none() => opts.no_config = true,
            "--root" => opts.root = Some(value(inline)?),
            "--format" => match value(inline)?.as_str() {
                "text" => opts.format = LintFormat::Text,
                "json" => opts.format = LintFormat::Json,
                "sarif" => opts.format = LintFormat::Sarif,
                other => {
                    return Err(ArgError::lint(format!(
                        "--format must be 'text', 'json' or 'sarif', not '{other}'"
                    )));
                }
            },
            "--encoding" => {
                let enc = value(inline)?;
                if domq::lookup_encoding(&enc).is_none() {
                    return Err(ArgError::lint(format!(
                        "unknown or unsupported encoding '{enc}' (supported: utf-8, utf-16le, utf-16be, windows-1252)"
                    )));
                }
                opts.encoding = Some(enc);
            }
            "-" => opts.files.push(arg),
            _ if name.starts_with('-') => {
                let longs: Vec<&'static str> = LINT_OPTIONS.iter().map(|o| o.long).collect();
                let hint = match name.strip_prefix("--") {
                    Some(long) => did_you_mean(long, &longs),
                    None => String::new(),
                };
                return Err(ArgError::lint(format!("unknown lint option '{arg}'{hint}")));
            }
            _ => opts.files.push(arg),
        }
    }
    if opts.no_config && opts.config.is_some() {
        return Err(ArgError::lint(
            "--config and --no-config cannot be combined".into(),
        ));
    }
    Ok(Command::Lint(opts))
}

/// Parse the arguments after `diff`: options and the two files.
fn parse_diff(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    let mut opts = DiffOptions::default();
    let mut files: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--" {
            files.extend(args.by_ref());
            break;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        match name {
            "-h" | "--help" => return Ok(Command::DiffHelp),
            "-j" | "--json" if inline.is_none() => opts.json = true,
            "-q" | "--brief" if inline.is_none() => opts.brief = true,
            "--comments" if inline.is_none() => opts.comments = true,
            "--encoding" => {
                let enc = inline
                    .or_else(|| args.next())
                    .ok_or_else(|| ArgError::diff("option '--encoding' needs a value".into()))?;
                if domq::lookup_encoding(&enc).is_none() {
                    return Err(ArgError::diff(format!(
                        "unknown or unsupported encoding '{enc}' (supported: utf-8, utf-16le, utf-16be, windows-1252)"
                    )));
                }
                opts.encoding = Some(enc);
            }
            "-" => files.push(arg),
            _ if inline.is_some() && DIFF_OPTIONS.iter().any(|o| name.get(2..) == Some(o.long)) => {
                return Err(ArgError::diff(format!("option '{name}' takes no value")));
            }
            _ if name.starts_with('-') => {
                let longs: Vec<&'static str> = DIFF_OPTIONS.iter().map(|o| o.long).collect();
                let hint = match name.strip_prefix("--") {
                    Some(long) => did_you_mean(long, &longs),
                    None => String::new(),
                };
                return Err(ArgError::diff(format!("unknown diff option '{arg}'{hint}")));
            }
            _ => files.push(arg),
        }
    }
    if opts.json && opts.brief {
        return Err(ArgError::diff(
            "--json and --brief cannot be combined".into(),
        ));
    }
    let [a, b] = <[String; 2]>::try_from(files).map_err(|files| {
        ArgError::diff(format!(
            "domq diff compares two documents, A and B (got {})",
            files.len()
        ))
    })?;
    if a == "-" && b == "-" {
        return Err(ArgError::diff(
            "only one of A and B can be '-' (stdin)".into(),
        ));
    }
    opts.a = a;
    opts.b = b;
    Ok(Command::Diff(opts))
}

/// Parse the arguments after `llms-txt`: options, DIR and PAGEs.
fn parse_llms(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    let mut opts = LlmsOptions::default();
    let mut operands: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--" {
            operands.extend(args.by_ref());
            break;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let long = match name {
            "-b" => "--base-url",
            "-o" => "--output",
            "-h" => "--help",
            name => name,
        };
        let opt = long
            .strip_prefix("--")
            .and_then(|l| LLMS_OPTIONS.iter().find(|o| o.long == l));
        let Some(opt) = opt else {
            if name.starts_with('-') && name != "-" {
                let longs: Vec<&'static str> = LLMS_OPTIONS.iter().map(|o| o.long).collect();
                let hint = match name.strip_prefix("--") {
                    Some(long) => did_you_mean(long, &longs),
                    None => String::new(),
                };
                return Err(ArgError::llms(format!(
                    "unknown llms-txt option '{arg}'{hint}"
                )));
            }
            operands.push(arg);
            continue;
        };
        if opt.long == "help" {
            return Ok(Command::LlmsHelp);
        }
        let value = inline
            .or_else(|| args.next())
            .ok_or_else(|| ArgError::llms(format!("option '{long}' needs a value")))?;
        match opt.long {
            "base-url" => {
                if !is_absolute_url(&value) {
                    return Err(ArgError::llms(
                        "--base-url must be an absolute URL (scheme://…)".into(),
                    ));
                }
                opts.base_url = Some(value);
            }
            "output" => opts.output = Some(value),
            "title" => opts.title = Some(value),
            "description" => opts.description = Some(value),
            "exclude" => opts.exclude.push(value),
            _ => opts.optional.push(value),
        }
    }
    let mut operands = operands.into_iter();
    opts.dir = operands
        .next()
        .ok_or_else(|| ArgError::llms("domq llms-txt needs a DIR: the built site".into()))?;
    opts.pages = operands.collect();
    Ok(Command::LlmsTxt(opts))
}

/// Parse the arguments after `mcp`, or after `serve` (which takes an ADDR
/// instead of `--http`).
fn parse_server(mut args: impl Iterator<Item = String>, serve: bool) -> Result<Command, ArgError> {
    let (command, err): (&str, fn(String) -> ArgError) = if serve {
        ("serve", ArgError::serve)
    } else {
        ("mcp", ArgError::mcp)
    };
    let options = if serve { SERVE_OPTIONS } else { MCP_OPTIONS };
    let mut opts = McpOptions::default();
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |inline: Option<String>| {
            inline
                .or_else(|| args.next())
                .ok_or_else(|| err(format!("option '{name}' needs a value")))
        };
        match name {
            "-h" | "--help" if inline.is_none() => {
                return Ok(if serve {
                    Command::ServeHelp
                } else {
                    Command::McpHelp
                });
            }
            "--http" if !serve => opts.http = Some(listen_addr(&value(inline)?).map_err(err)?),
            "--allow-read" => {
                let dir = crate::sandbox::allowed_dir(&value(inline)?).map_err(err)?;
                opts.allow_read.push(dir);
            }
            "--max-input-bytes" => {
                opts.max_input_bytes = size(name, &value(inline)?).map_err(err)?
            }
            "--max-output-bytes" => {
                opts.max_output_bytes = size(name, &value(inline)?).map_err(err)?;
            }
            "--max-nodes" => opts.max_nodes = count(name, &value(inline)?).map_err(err)?,
            "--max-depth" => opts.max_depth = count(name, &value(inline)?).map_err(err)?,
            _ if name.starts_with('-') => {
                let longs: Vec<&'static str> = options.iter().map(|o| o.long).collect();
                let hint = match name.strip_prefix("--") {
                    Some(long) => did_you_mean(long, &longs),
                    None => String::new(),
                };
                return Err(err(format!("unknown {command} option '{arg}'{hint}")));
            }
            _ if serve && opts.http.is_none() => opts.http = Some(listen_addr(&arg).map_err(err)?),
            _ => {
                let takes = if serve { "one ADDR" } else { "options only" };
                return Err(err(format!(
                    "unexpected argument '{arg}' (domq {command} takes {takes})"
                )));
            }
        }
    }
    if serve {
        opts.http
            .get_or_insert_with(|| DEFAULT_SERVE_ADDR.to_string());
        return Ok(Command::Serve(opts));
    }
    Ok(Command::Mcp(opts))
}

/// Where `domq serve` listens without an ADDR.
pub(crate) const DEFAULT_SERVE_ADDR: &str = "127.0.0.1:8808";

/// The address to listen on for `ADDR`: `PORT` (or `:PORT`) is on
/// 127.0.0.1, so that nothing is exposed by accident; `HOST:PORT` is as
/// given.
fn listen_addr(addr: &str) -> Result<String, String> {
    let addr = addr.trim();
    let port = addr.rsplit_once(':').map_or(addr, |(_, port)| port);
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err()
    {
        return Err(format!(
            "'{addr}' is not an address to listen on: give PORT or HOST:PORT"
        ));
    }
    let host = addr.strip_suffix(port).and_then(|a| a.strip_suffix(':'));
    Ok(match host {
        None | Some("") => format!("127.0.0.1:{port}"),
        Some(_) => addr.to_string(),
    })
}

/// A whole number of things, for `--max-nodes` and `--max-depth`.
fn count(option: &str, value: &str) -> Result<usize, String> {
    value
        .trim()
        .parse()
        .map_err(|_| format!("{option} takes a whole number, not '{value}'"))
}

/// A size in bytes: a whole number, or one with a K, M or G suffix (1024
/// based; `10M`, `512KiB`, `1gb`).
fn size(option: &str, value: &str) -> Result<usize, String> {
    let lower = value.trim().to_ascii_lowercase();
    let number = lower.trim_end_matches("ib").trim_end_matches('b');
    let (digits, shift) = match number.char_indices().last() {
        Some((at, 'k')) => (number.get(..at), 10),
        Some((at, 'm')) => (number.get(..at), 20),
        Some((at, 'g')) => (number.get(..at), 30),
        _ => (Some(number), 0),
    };
    digits
        .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|d| d.parse::<usize>().ok())
        .and_then(|n| n.checked_mul(1usize << shift))
        .ok_or_else(|| {
            format!("{option} takes a size in bytes, such as 1048576, 512K or 10M, not '{value}'")
        })
}

/// A shell `domq completions` writes a script for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

/// The shells, by the names `domq completions` takes (`pwsh` is what
/// Homebrew's `generate_completions_from_executable` passes for PowerShell).
const SHELLS: &[(&str, Shell)] = &[
    ("bash", Shell::Bash),
    ("zsh", Shell::Zsh),
    ("fish", Shell::Fish),
    ("powershell", Shell::Powershell),
    ("pwsh", Shell::Powershell),
];

/// The shell names `domq completions` documents.
pub(crate) const SHELL_NAMES: &[&str] = &["bash", "zsh", "fish", "powershell"];

/// Parse the arguments after `completions`: one SHELL.
fn parse_completions(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    let shells = "bash, zsh, fish or powershell";
    let shell = match args.next().as_deref() {
        None => {
            return Err(ArgError::new(format!(
                "domq completions needs a SHELL: {shells}"
            )));
        }
        Some("-h" | "--help") => return Ok(Command::Help),
        Some(name) => match SHELLS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some(&(_, shell)) => shell,
            None => {
                let hint = match closest(name, SHELL_NAMES.iter().copied()) {
                    Some(shell) => format!("; did you mean '{shell}'?"),
                    None => String::new(),
                };
                return Err(ArgError::new(format!(
                    "unknown shell '{name}' (domq completions supports {shells}{hint})"
                )));
            }
        },
    };
    match args.next() {
        None => Ok(Command::Completions(shell)),
        Some(arg) => Err(ArgError::new(format!(
            "unexpected argument '{arg}' (domq completions takes one SHELL)"
        ))),
    }
}

/// Parse the arguments after `man`: none.
fn parse_man(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    match args.next().as_deref() {
        None => Ok(Command::Man),
        Some("-h" | "--help") => Ok(Command::Help),
        Some(arg) => Err(ArgError::new(format!(
            "unexpected argument '{arg}' (domq man takes no options)"
        ))),
    }
}

/// The default and the largest `--max-chars`, as for the MCP `chunks` tool.
pub(crate) const DEFAULT_CHUNK_CHARS: usize = 2000;
pub(crate) const MAX_CHUNK_CHARS: usize = 1_000_000;

/// Reject flag combinations that have no sensible meaning.
fn validate(opts: &mut Options) -> Result<(), ArgError> {
    let err = |msg: String| Err(ArgError::new(msg));
    if opts.max_chars.is_some() && !opts.chunks {
        return err("--max-chars needs --chunks".into());
    }
    if opts.region.is_some() && !opts.links {
        return err("--region needs --links".into());
    }
    if opts.chunks && opts.markdown_links.is_some() {
        return err(
            "--markdown-links cannot be combined with --chunks (chunks keep links inline, \
             so each one stands alone)"
                .into(),
        );
    }
    if opts.chunks && opts.frontmatter {
        return err("--frontmatter cannot be combined with --chunks".into());
    }
    let chunk_syntax = [
        (opts.markdown_headings.is_some(), "--markdown-headings"),
        (opts.markdown_fence.is_some(), "--markdown-fence"),
    ]
    .into_iter()
    .find_map(|(set, flag)| set.then_some(flag));
    if let Some(flag) = chunk_syntax.filter(|_| opts.chunks) {
        return err(format!(
            "{flag} cannot be combined with --chunks (chunks are split at # headings \
             and keep ``` code fences)"
        ));
    }
    let markdown_option = [
        (opts.markdown_links.is_some(), "--markdown-links"),
        (opts.markdown_images.is_some(), "--markdown-images"),
        (opts.markdown_drop_data_uris, "--markdown-drop-data-uris"),
        (opts.markdown_headings.is_some(), "--markdown-headings"),
        (opts.markdown_bullet.is_some(), "--markdown-bullet"),
        (opts.markdown_emphasis.is_some(), "--markdown-emphasis"),
        (opts.markdown_fence.is_some(), "--markdown-fence"),
        (!opts.markdown_keep.is_empty(), "--markdown-keep"),
        (!opts.markdown_skip.is_empty(), "--markdown-skip"),
        (opts.frontmatter, "--frontmatter"),
        (opts.llm, "--llm"),
    ]
    .into_iter()
    .find_map(|(set, flag)| set.then_some(flag));
    if opts.article && opts.frontmatter {
        return err(
            "--frontmatter cannot be combined with --article (its JSON has the metadata)".into(),
        );
    }
    if opts.min_confidence.is_some() && !opts.main && !opts.article {
        return err("--min-confidence needs --main or --article".into());
    }
    // With --chunks and --article, they shape the chunks' or article's
    // Markdown.
    if let Some(flag) = markdown_option.filter(|_| !opts.chunks && !opts.article) {
        match opts.mode {
            Mode::Html => opts.mode = Mode::Markdown,
            Mode::Markdown => {}
            mode => return err(format!("{flag} needs -m/--markdown (got {})", mode.flag())),
        }
    }
    // Text options imply -t, like Markdown options imply -m. --wrap is one
    // of both (and shapes the chunks' Markdown).
    if opts.align_tables {
        match opts.mode {
            Mode::Html => opts.mode = Mode::Text,
            Mode::Text => {}
            mode => {
                return err(format!(
                    "--align-tables needs -t/--text (got {})",
                    mode.flag()
                ));
            }
        }
    }
    if opts.wrap.is_some() && !opts.chunks {
        match opts.mode {
            Mode::Html => opts.mode = Mode::Text,
            Mode::Text | Mode::Markdown => {}
            mode => {
                return err(format!(
                    "--wrap needs -t/--text or -m/--markdown (got {})",
                    mode.flag()
                ));
            }
        }
    }
    let text_option = [
        (opts.wrap.is_some() && !opts.chunks, "--wrap"),
        (opts.align_tables, "--align-tables"),
    ]
    .into_iter()
    .find_map(|(set, flag)| set.then_some(flag));
    if opts.tokens && opts.mode == Mode::Count {
        return err("--tokens and --count cannot be combined".into());
    }
    let tasks: Vec<&str> = [
        (!opts.extract.is_empty(), "--extract"),
        (opts.links, "--links"),
        (opts.meta, "--meta"),
        (opts.article, "--article"),
        (opts.outline, "--outline"),
        (opts.forms, "--forms"),
        (opts.fingerprint, "--fingerprint"),
        (opts.chunks, "--chunks"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if let [a, b, ..] = tasks.as_slice() {
        return err(format!("{a} and {b} cannot be combined"));
    }
    if let Some(&task) = tasks.first() {
        if let Some(flag) = text_option {
            return err(format!("{flag} cannot be combined with {task}"));
        }
        if opts.attribute.is_some() {
            return err(format!("{task} cannot be combined with --attribute"));
        }
        let fits = match opts.mode {
            Mode::Html | Mode::Json | Mode::Jsonl => true,
            // Links and outline are text lines (`-t` is the default); they,
            // forms and chunks are countable.
            Mode::Text => opts.links || opts.outline || opts.fingerprint,
            Mode::Count => {
                opts.links || opts.outline || opts.forms || opts.fingerprint || opts.chunks
            }
            Mode::Markdown | Mode::Csv => false,
        };
        if !fits {
            return err(format!(
                "{task} cannot be combined with {}",
                opts.mode.flag()
            ));
        }
        if opts.meta && !opts.selector.is_empty() {
            return err("--meta takes no SELECTOR (it describes the whole page)".into());
        }
        if opts.article && !opts.selector.is_empty() {
            return err("--article takes no SELECTOR (it reads the whole page)".into());
        }
    }
    if let Some(flag) = text_option.filter(|_| opts.attribute.is_some()) {
        return err(format!("{flag} cannot be combined with --attribute"));
    }
    if matches!(opts.mode, Mode::Csv | Mode::Markdown) && opts.attribute.is_some() {
        return err(format!(
            "{} cannot be combined with --attribute",
            opts.mode.flag()
        ));
    }
    Ok(())
}

/// One documented command-line option. The tables of them ([`FLAGS`],
/// [`LINT_OPTIONS`]) are what parsing, "did you mean" suggestions and shell
/// completions read, and tests hold them to the help text, so none of them
/// can drift from `--help`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Opt {
    /// Without the leading `--`.
    pub long: &'static str,
    pub short: Option<char>,
    /// The value's name in the help (`NAME` in `--attribute <NAME>`), for an
    /// option that takes one.
    pub value: Option<&'static str>,
    /// The values it accepts, when that is a fixed set.
    pub choices: &'static [&'static str],
    /// Whether it may be given more than once.
    pub repeatable: bool,
}

impl Opt {
    /// Whether its value names a file (or a directory).
    pub fn takes_file(&self) -> bool {
        matches!(self.value, Some("FILE" | "DIR"))
    }

    const fn repeatable(self) -> Opt {
        Opt {
            repeatable: true,
            ..self
        }
    }
}

const fn switch(long: &'static str, short: Option<char>) -> Opt {
    Opt {
        long,
        short,
        value: None,
        choices: &[],
        repeatable: false,
    }
}

const fn valued(long: &'static str, short: Option<char>, value: &'static str) -> Opt {
    Opt {
        long,
        short,
        value: Some(value),
        choices: &[],
        repeatable: false,
    }
}

const fn choice(long: &'static str, value: &'static str, choices: &'static [&'static str]) -> Opt {
    Opt {
        long,
        short: None,
        value: Some(value),
        choices,
        repeatable: false,
    }
}

/// The regions `--region` takes: `domq::LinkRegion`'s names.
pub(crate) const REGIONS: &[&str] = &[
    "content",
    "navigation",
    "header",
    "footer",
    "sidebar",
    "pagination",
    "other",
];

/// The encodings `--encoding` documents (it also takes their aliases).
const ENCODINGS: &[&str] = &["utf-8", "utf-16le", "utf-16be", "windows-1252"];

/// Every option of the main command, in `--help` order.
const FLAGS: &[(Flag, Opt)] = &[
    (Flag::Attribute, valued("attribute", Some('a'), "NAME")),
    (Flag::Text, switch("text", Some('t'))),
    (Flag::Markdown, switch("markdown", Some('m'))),
    (Flag::Json, switch("json", Some('j'))),
    (Flag::Jsonl, switch("jsonl", None)),
    (Flag::Csv, switch("csv", None)),
    (Flag::Count, switch("count", Some('c'))),
    (Flag::Pretty, switch("pretty", Some('p'))),
    (Flag::First, switch("first", Some('1'))),
    (
        Flag::IgnoreWhitespace,
        switch("ignore-whitespace", Some('w')),
    ),
    (Flag::ExitStatus, switch("exit-status", None)),
    (Flag::Wrap, valued("wrap", None, "N")),
    (Flag::AlignTables, switch("align-tables", None)),
    (
        Flag::MarkdownLinks,
        choice(
            "markdown-links",
            "STYLE",
            &["inline", "reference", "footer"],
        ),
    ),
    (
        Flag::MarkdownImages,
        choice("markdown-images", "STYLE", &["keep", "alt", "drop"]),
    ),
    (
        Flag::MarkdownDropDataUris,
        switch("markdown-drop-data-uris", None),
    ),
    (
        Flag::MarkdownHeadings,
        choice("markdown-headings", "STYLE", &["atx", "setext"]),
    ),
    (
        Flag::MarkdownBullet,
        choice("markdown-bullet", "STYLE", &["dash", "star", "plus"]),
    ),
    (
        Flag::MarkdownEmphasis,
        choice("markdown-emphasis", "STYLE", &["star", "underscore"]),
    ),
    (
        Flag::MarkdownFence,
        choice("markdown-fence", "STYLE", &["backtick", "tilde"]),
    ),
    (
        Flag::MarkdownKeep,
        valued("markdown-keep", None, "TAGS").repeatable(),
    ),
    (
        Flag::MarkdownSkip,
        valued("markdown-skip", None, "TAGS").repeatable(),
    ),
    (Flag::Frontmatter, switch("frontmatter", None)),
    (Flag::Llm, switch("llm", None)),
    (Flag::Tokens, switch("tokens", None)),
    (
        Flag::Extract,
        valued("extract", Some('e'), "NAME=SPEC").repeatable(),
    ),
    (Flag::Links, switch("links", None)),
    (Flag::Region, choice("region", "REGION", REGIONS)),
    (Flag::Meta, switch("meta", None)),
    (Flag::Article, switch("article", None)),
    (Flag::Outline, switch("outline", None)),
    (Flag::Forms, switch("forms", None)),
    (Flag::Fingerprint, switch("fingerprint", None)),
    (Flag::Chunks, switch("chunks", None)),
    (Flag::MaxChars, valued("max-chars", None, "N")),
    (
        Flag::Remove,
        valued("remove-nodes", Some('r'), "SEL").repeatable(),
    ),
    (Flag::Main, switch("main", None)),
    (Flag::MinConfidence, valued("min-confidence", None, "SCORE")),
    (Flag::Base, valued("base", Some('b'), "URL")),
    (Flag::DetectBase, switch("detect-base", Some('B'))),
    (Flag::StripTracking, switch("strip-tracking", None)),
    (
        Flag::Filename,
        valued("filename", Some('f'), "FILE").repeatable(),
    ),
    (Flag::NoFilename, switch("no-filename", None)),
    (Flag::Output, valued("output", Some('o'), "FILE")),
    (Flag::Encoding, choice("encoding", "LABEL", ENCODINGS)),
    (Flag::Help, switch("help", Some('h'))),
    (Flag::Version, switch("version", Some('V'))),
];

/// Undocumented spellings kept for compatibility, and what they stand for.
const ALIASES: &[(&str, &str)] = &[("remove", "remove-nodes"), ("file", "filename")];

/// Every option of `domq mcp`, in `domq mcp --help` order.
pub(crate) const MCP_OPTIONS: &[Opt] = &[
    valued("http", None, "ADDR"),
    valued("allow-read", None, "DIR").repeatable(),
    valued("max-input-bytes", None, "SIZE"),
    valued("max-nodes", None, "N"),
    valued("max-depth", None, "N"),
    valued("max-output-bytes", None, "SIZE"),
    switch("help", Some('h')),
];

/// Every option of `domq serve`, in `domq serve --help` order.
pub(crate) const SERVE_OPTIONS: &[Opt] = &[
    valued("allow-read", None, "DIR").repeatable(),
    valued("max-input-bytes", None, "SIZE"),
    valued("max-nodes", None, "N"),
    valued("max-depth", None, "N"),
    valued("max-output-bytes", None, "SIZE"),
    switch("help", Some('h')),
];

/// Every option of `domq lint`, in `domq lint --help` order.
pub(crate) const LINT_OPTIONS: &[Opt] = &[
    choice("format", "FORMAT", &["text", "json", "sarif"]),
    valued("allow", None, "RULE").repeatable(),
    valued("deny", None, "RULE").repeatable(),
    valued("config", None, "FILE"),
    switch("no-config", None),
    valued("root", None, "DIR"),
    switch("summary", None),
    switch("quiet", Some('q')),
    choice("encoding", "LABEL", ENCODINGS),
    switch("help", Some('h')),
];

/// Every option of `domq diff`, in `domq diff --help` order.
pub(crate) const DIFF_OPTIONS: &[Opt] = &[
    switch("json", Some('j')),
    switch("brief", Some('q')),
    switch("comments", None),
    choice("encoding", "LABEL", ENCODINGS),
    switch("help", Some('h')),
];

/// Every option of `domq llms-txt`, in `domq llms-txt --help` order.
pub(crate) const LLMS_OPTIONS: &[Opt] = &[
    valued("base-url", Some('b'), "URL"),
    valued("output", Some('o'), "DIR"),
    valued("title", None, "TEXT"),
    valued("description", None, "TEXT"),
    valued("exclude", None, "PATTERN").repeatable(),
    valued("optional", None, "PATTERN").repeatable(),
    switch("help", Some('h')),
];

/// The subcommands, each only recognised as the first argument, with what
/// they do.
pub(crate) const SUBCOMMANDS: &[(&str, &str)] = &[
    ("lint", "Check HTML for accessibility and markup problems"),
    ("diff", "Compare two HTML documents by their structure"),
    (
        "llms-txt",
        "Write llms.txt and llms-full.txt for a built static site",
    ),
    ("mcp", "Run an MCP server for AI agents, over stdio or HTTP"),
    ("serve", "Serve the MCP tools as a REST API over HTTP"),
    ("completions", "Print a shell completion script"),
    ("man", "Print the man page"),
];

/// The subcommands that take options and files, with their help text and
/// options: what completions and the man page are made from.
pub(crate) const FILE_SUBCOMMANDS: &[(&str, &str, &[Opt])] = &[
    ("lint", LINT_HELP, LINT_OPTIONS),
    ("diff", DIFF_HELP, DIFF_OPTIONS),
    ("llms-txt", LLMS_HELP, LLMS_OPTIONS),
];

/// The subcommands' names.
fn subcommands() -> impl Iterator<Item = &'static str> {
    SUBCOMMANDS.iter().map(|&(name, _)| name)
}

/// The main command's options.
pub(crate) fn main_options() -> impl Iterator<Item = &'static Opt> {
    FLAGS.iter().map(|(_, opt)| opt)
}

/// The edit distance between `a` and `b` in characters, where inserting,
/// deleting or replacing a character or swapping two adjacent ones each
/// count 1 (the optimal string alignment distance).
fn edit_distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let at = |row: &[usize], k: usize| row.get(k).copied().unwrap_or(usize::MAX - 1);
    // Rows i-2 and i-1 of the dynamic programming table.
    let mut before: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut row = Vec::with_capacity(b.len() + 1);
        row.push(i + 1);
        for (j, &cb) in b.iter().enumerate() {
            let mut d = (at(&prev, j + 1) + 1)
                .min(at(&row, j) + 1)
                .min(at(&prev, j) + usize::from(ca != cb));
            let swapped = i > 0 && j > 0 && a.get(i - 1) == Some(&cb) && b.get(j - 1) == Some(&ca);
            if swapped {
                d = d.min(at(&before, j - 1) + 1);
            }
            row.push(d);
        }
        before = std::mem::replace(&mut prev, row);
    }
    prev.last().copied().unwrap_or(0)
}

/// The candidate that `word` is most likely a typo of: the closest one, at
/// most a third of `word`'s length away (1 or 2 edits).
pub(crate) fn closest<'c>(
    word: &str,
    candidates: impl IntoIterator<Item = &'c str>,
) -> Option<&'c str> {
    let len = word.chars().count();
    let limit = (len / 3).clamp(1, 2);
    candidates
        .into_iter()
        // The distance is at least the difference in length: skip the
        // candidates that cannot be close without computing it.
        .filter(|c| c.chars().count().abs_diff(len) <= limit)
        .map(|c| (edit_distance(word, c), c))
        .filter(|&(d, _)| d > 0 && d <= limit)
        .min_by_key(|&(d, _)| d)
        .map(|(_, c)| c)
}

/// The long option that `name` (an unknown one, without `--`) is most
/// likely a typo or an abbreviation of.
fn suggest_long(name: &str, options: &[&'static str]) -> Option<&'static str> {
    closest(name, options.iter().copied()).or_else(|| {
        let mut prefixed = options.iter().filter(|long| long.starts_with(name));
        match (prefixed.next(), prefixed.next()) {
            (Some(&long), None) if name.chars().count() >= 2 => Some(long),
            _ => None,
        }
    })
}

/// ` (did you mean '--NAME'?)` for an unknown `--name`, or nothing.
fn did_you_mean(name: &str, options: &[&'static str]) -> String {
    match suggest_long(name, options) {
        Some(long) => format!(" (did you mean '--{long}'?)"),
        None => String::new(),
    }
}

/// The error for an unknown long option of the main command.
fn unknown_long(name: &str) -> ArgError {
    let hint = match subcommands().find(|&cmd| cmd == name) {
        Some(cmd) => format!(" (did you mean 'domq {cmd}'?)"),
        None => {
            let longs: Vec<&'static str> = main_options().map(|o| o.long).collect();
            did_you_mean(name, &longs)
        }
    };
    ArgError::new(format!("unknown option '--{name}'{hint}"))
}

/// Element names that are one typo away from a subcommand, so a selector,
/// not a misspelt `domq lint` (`link`), `domq mcp` (`map`) or `domq man`
/// (`main`).
const NEAR_SUBCOMMANDS: &[&str] = &["link", "line", "map", "main"];

/// The subcommand that a first argument (which is not one) looks like a
/// typo of.
fn subcommand_typo(first: &str) -> Option<&'static str> {
    if NEAR_SUBCOMMANDS.contains(&first) {
        return None;
    }
    closest(first, subcommands())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flag {
    Attribute,
    Text,
    Markdown,
    Json,
    Jsonl,
    Csv,
    Count,
    Pretty,
    First,
    IgnoreWhitespace,
    ExitStatus,
    Extract,
    Links,
    Region,
    Meta,
    Article,
    Outline,
    Forms,
    Fingerprint,
    Chunks,
    MaxChars,
    Remove,
    Main,
    MinConfidence,
    Base,
    DetectBase,
    StripTracking,
    Filename,
    NoFilename,
    Output,
    Encoding,
    MarkdownLinks,
    MarkdownImages,
    MarkdownDropDataUris,
    MarkdownHeadings,
    MarkdownBullet,
    MarkdownEmphasis,
    MarkdownFence,
    MarkdownKeep,
    MarkdownSkip,
    Frontmatter,
    Llm,
    Tokens,
    Wrap,
    AlignTables,
    Help,
    Version,
}

impl Flag {
    fn from_long(name: &str) -> Option<Flag> {
        let name = ALIASES
            .iter()
            .find(|(alias, _)| *alias == name)
            .map_or(name, |(_, long)| long);
        FLAGS
            .iter()
            .find(|(_, opt)| opt.long == name)
            .map(|&(flag, _)| flag)
    }

    fn from_short(c: char) -> Option<Flag> {
        FLAGS
            .iter()
            .find(|(_, opt)| opt.short == Some(c))
            .map(|&(flag, _)| flag)
    }

    fn takes_value(self) -> bool {
        FLAGS
            .iter()
            .any(|(flag, opt)| *flag == self && opt.value.is_some())
    }
}

/// Whether `url` is an absolute URL with a scheme and authority or path (`scheme://…`).
pub(crate) fn is_absolute_url(url: &str) -> bool {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && !rest.trim().is_empty()
}

fn apply_value(opts: &mut Options, flag: Flag, value: String) -> Result<(), ArgError> {
    match flag {
        Flag::Attribute => opts.attribute = Some(value),
        Flag::Extract => {
            let field = Field::parse(&value).map_err(ArgError::new)?;
            if opts.extract.iter().any(|f| f.name == field.name) {
                return Err(ArgError::new(format!(
                    "--extract name '{}' is used twice",
                    field.name
                )));
            }
            opts.extract.push(field);
        }
        Flag::Remove => opts.remove.push(value),
        Flag::Base => {
            if !is_absolute_url(&value) {
                return Err(ArgError::new(
                    "--base must be an absolute URL (scheme://…)".into(),
                ));
            }
            opts.base = Some(value);
        }
        Flag::Filename => opts.inputs.push(value),
        Flag::MaxChars => match value.trim().parse::<usize>() {
            Ok(n) if (1..=MAX_CHUNK_CHARS).contains(&n) => opts.max_chars = Some(n),
            _ => {
                return Err(ArgError::new(format!(
                    "--max-chars must be a whole number from 1 to {MAX_CHUNK_CHARS}, not '{value}'"
                )));
            }
        },
        Flag::Wrap => match value.trim().parse::<usize>() {
            Ok(n) => opts.wrap = Some(n),
            Err(_) => {
                return Err(ArgError::new(format!(
                    "--wrap must be a whole number of columns, not '{value}'"
                )));
            }
        },
        Flag::Output => opts.output = Some(value),
        Flag::MinConfidence => match value.trim().parse::<f64>() {
            Ok(score) if (0.0..=1.0).contains(&score) => opts.min_confidence = Some(score),
            _ => {
                return Err(ArgError::new(format!(
                    "--min-confidence must be a number from 0 to 1, not '{value}'"
                )));
            }
        },
        Flag::Encoding => {
            if domq::lookup_encoding(&value).is_none() {
                return Err(ArgError::new(format!(
                    "unknown or unsupported encoding '{value}' (supported: utf-8, utf-16le, utf-16be, windows-1252)"
                )));
            }
            opts.encoding = Some(value);
        }
        Flag::MarkdownLinks => {
            let val = value.to_ascii_lowercase();
            if !matches!(val.as_str(), "inline" | "reference" | "footer") {
                return Err(ArgError::new(format!(
                    "invalid --markdown-links: {:?} (expected inline, reference or footer)",
                    value
                )));
            }
            opts.markdown_links = Some(val);
        }
        Flag::Region => {
            let val = value.to_ascii_lowercase();
            if !REGIONS.contains(&val.as_str()) {
                return Err(ArgError::new(format!(
                    "invalid --region: {value:?} (expected {})",
                    REGIONS.join(", ")
                )));
            }
            opts.region = Some(val);
        }
        Flag::MarkdownImages => {
            let val = value.to_ascii_lowercase();
            if !matches!(val.as_str(), "keep" | "alt" | "drop") {
                return Err(ArgError::new(format!(
                    "invalid --markdown-images: {:?} (expected keep, alt or drop)",
                    value
                )));
            }
            opts.markdown_images = Some(val);
        }
        Flag::MarkdownHeadings => {
            opts.markdown_headings = Some(match value.to_ascii_lowercase().as_str() {
                "atx" => domq::HeadingStyle::Atx,
                "setext" => domq::HeadingStyle::Setext,
                _ => {
                    return Err(ArgError::new(format!(
                        "invalid --markdown-headings: {value:?} (expected atx or setext)"
                    )));
                }
            });
        }
        Flag::MarkdownBullet | Flag::MarkdownEmphasis | Flag::MarkdownFence => {
            let (name, choices): (&str, &[(&str, char)]) = match flag {
                Flag::MarkdownBullet => (
                    "--markdown-bullet",
                    &[("dash", '-'), ("star", '*'), ("plus", '+')],
                ),
                Flag::MarkdownEmphasis => {
                    ("--markdown-emphasis", &[("star", '*'), ("underscore", '_')])
                }
                _ => ("--markdown-fence", &[("backtick", '`'), ("tilde", '~')]),
            };
            // The name, or the character itself.
            let val = value.to_ascii_lowercase();
            let Some(&(_, c)) = choices
                .iter()
                .find(|&&(n, c)| n == val || val.chars().eq([c]))
            else {
                let names: Vec<&str> = choices.iter().map(|&(n, _)| n).collect();
                return Err(ArgError::new(format!(
                    "invalid {name}: {value:?} (expected {})",
                    names.join(", ")
                )));
            };
            let slot = match flag {
                Flag::MarkdownBullet => &mut opts.markdown_bullet,
                Flag::MarkdownEmphasis => &mut opts.markdown_emphasis,
                _ => &mut opts.markdown_fence,
            };
            *slot = Some(c);
        }
        Flag::MarkdownKeep | Flag::MarkdownSkip => {
            let tags = value
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_ascii_lowercase);
            if flag == Flag::MarkdownKeep {
                opts.markdown_keep.extend(tags);
            } else {
                opts.markdown_skip.extend(tags);
            }
        }
        _ => {}
    }
    Ok(())
}

/// Apply a value-less flag; returns a command that short-circuits parsing.
fn apply_switch(opts: &mut Options, flag: Flag) -> Result<Option<Command>, ArgError> {
    let mode = match flag {
        Flag::Text => Mode::Text,
        Flag::Markdown => Mode::Markdown,
        Flag::Json => Mode::Json,
        Flag::Jsonl => Mode::Jsonl,
        Flag::Csv => Mode::Csv,
        Flag::Count => Mode::Count,
        Flag::MarkdownDropDataUris => {
            opts.markdown_drop_data_uris = true;
            return Ok(None);
        }
        Flag::Frontmatter => {
            opts.frontmatter = true;
            return Ok(None);
        }
        Flag::Llm => {
            opts.llm = true;
            return Ok(None);
        }
        Flag::Tokens => {
            opts.tokens = true;
            return Ok(None);
        }
        Flag::AlignTables => {
            opts.align_tables = true;
            return Ok(None);
        }
        Flag::Pretty => {
            opts.pretty = true;
            return Ok(None);
        }
        Flag::First => {
            opts.first = true;
            return Ok(None);
        }
        Flag::IgnoreWhitespace => {
            opts.ignore_whitespace = true;
            return Ok(None);
        }
        Flag::ExitStatus => {
            opts.exit_status = true;
            return Ok(None);
        }
        Flag::Links => {
            opts.links = true;
            return Ok(None);
        }
        Flag::Meta => {
            opts.meta = true;
            return Ok(None);
        }
        Flag::Article => {
            opts.article = true;
            return Ok(None);
        }
        Flag::Outline => {
            opts.outline = true;
            return Ok(None);
        }
        Flag::Forms => {
            opts.forms = true;
            return Ok(None);
        }
        Flag::Fingerprint => {
            opts.fingerprint = true;
            return Ok(None);
        }
        Flag::Chunks => {
            opts.chunks = true;
            return Ok(None);
        }
        Flag::Main => {
            opts.main = true;
            return Ok(None);
        }
        Flag::DetectBase => {
            opts.detect_base = true;
            return Ok(None);
        }
        Flag::StripTracking => {
            opts.strip_tracking = true;
            return Ok(None);
        }
        Flag::NoFilename => {
            opts.no_filename = true;
            return Ok(None);
        }
        Flag::Help => return Ok(Some(Command::Help)),
        Flag::Version => return Ok(Some(Command::Version)),
        _ => return Ok(None),
    };
    // One output format: a second, different one is a mistake, not an
    // override (repeating the same flag is fine).
    if opts.mode != Mode::Html && opts.mode != mode {
        return Err(ArgError::new(format!(
            "{} and {} cannot be combined (pick one output format)",
            opts.mode.flag(),
            mode.flag()
        )));
    }
    opts.mode = mode;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn try_run(args: &[&str]) -> Result<Command, ArgError> {
        parse(args.iter().map(OsString::from))
    }

    fn run(args: &[&str]) -> Options {
        match try_run(args) {
            Ok(Command::Run(o)) => *o,
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn joins_selector_words() {
        assert_eq!(run(&["ul", ">", "li"]).selector, "ul > li");
    }

    #[test]
    fn short_value_forms() {
        assert_eq!(run(&["-a", "href", "a"]).attribute.as_deref(), Some("href"));
        assert_eq!(run(&["-ahref", "a"]).attribute.as_deref(), Some("href"));
        assert_eq!(
            run(&["--attribute=href"]).attribute.as_deref(),
            Some("href")
        );
    }

    #[test]
    fn bundled_switches() {
        let o = run(&["-tw1", "p"]);
        assert_eq!(o.mode, Mode::Text);
        assert!(o.ignore_whitespace && o.first);
        assert_eq!(o.selector, "p");
    }

    #[test]
    fn repeatable_remove() {
        assert_eq!(
            run(&["-r", "nav", "-r", "footer"]).remove,
            ["nav", "footer"]
        );
    }

    #[test]
    fn repeatable_filename() {
        let o = run(&[
            "-f",
            "a.html",
            "--filename=b.html",
            "-fc.html",
            "-file",
            "h1",
        ]);
        assert_eq!(o.inputs, ["a.html", "b.html", "c.html", "ile"]);
        assert!(!o.no_filename);
        assert!(run(&["--no-filename", "-f", "a", "-f", "b"]).no_filename);
        assert!(run(&[]).inputs.is_empty());
    }

    #[test]
    fn double_dash_ends_options() {
        assert_eq!(run(&["--", "-weird"]).selector, "-weird");
    }

    #[test]
    fn errors() {
        assert!(parse([OsString::from("--nope")]).is_err());
        assert!(parse([OsString::from("-a")]).is_err());
        assert!(parse([OsString::from("--text=1")]).is_err());
        let err = try_run(&["--encoding", "bogus"]).unwrap_err();
        assert_eq!(
            err.message,
            "unknown or unsupported encoding 'bogus' (supported: utf-8, utf-16le, utf-16be, windows-1252)"
        );
        assert_eq!(err.help, "domq --help");
        for bad in ["not a url", "/relative/", "htps://", "https://"] {
            let err = try_run(&["--base", bad]).unwrap_err();
            assert_eq!(err.message, "--base must be an absolute URL (scheme://…)");
            assert_eq!(err.help, "domq --help");

            let err = try_run(&["-b", bad]).unwrap_err();
            assert_eq!(err.message, "--base must be an absolute URL (scheme://…)");
            assert_eq!(err.help, "domq --help");
        }
    }

    #[test]
    fn absolute_urls() {
        assert!(is_absolute_url("https://example.com"));
        assert!(is_absolute_url("https://example.com/foo/bar"));
        assert!(is_absolute_url("http://localhost:3000"));
        assert!(is_absolute_url("file:///etc/hosts"));
        assert!(is_absolute_url("custom+scheme://host"));
        assert!(!is_absolute_url("/relative/"));
        assert!(!is_absolute_url("not a url"));
        assert!(!is_absolute_url("htps://"));
        assert!(!is_absolute_url("https://"));
        assert!(!is_absolute_url("https://   "));
        assert!(!is_absolute_url("://foo"));
        assert!(!is_absolute_url("1http://foo"));
        assert!(!is_absolute_url("mailto:user@example.com"));
    }

    #[test]
    fn help_and_version() {
        assert!(matches!(parse([OsString::from("-h")]), Ok(Command::Help)));
        assert!(matches!(
            parse([OsString::from("--version")]),
            Ok(Command::Version)
        ));
    }

    #[test]
    fn extract_fields() {
        let o = run(&["-e", "title=h1", "--extract=tags=.tag[]", "-eurl=a@href"]);
        let names: Vec<_> = o.extract.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["title", "tags", "url"]);
        assert!(try_run(&["-e", "title"]).is_err());
        assert!(try_run(&["-e", "a=h1", "-e", "a=h2"]).is_err());
    }

    #[test]
    fn new_switches() {
        let o = run(&["--main", "--links", "--jsonl", "--encoding", "latin1"]);
        assert!(o.main && o.links);
        assert_eq!(o.mode, Mode::Jsonl);
        assert_eq!(o.encoding.as_deref(), Some("latin1"));
        assert_eq!(run(&["--csv"]).mode, Mode::Csv);
        assert!(run(&["--meta", "-j"]).meta);
        assert_eq!(run(&["--links", "-c"]).mode, Mode::Count);
        assert!(run(&["--exit-status"]).exit_status);
        assert!(!run(&[]).exit_status);
        let o = run(&["--frontmatter"]);
        assert!(o.frontmatter);
        assert_eq!(o.mode, Mode::Markdown);
        let o = run(&["--llm", "--markdown-images", "keep"]);
        assert!(o.llm);
        assert_eq!(o.mode, Mode::Markdown);
        let md = o.markdown_options();
        assert!(md.minimal && md.drop_data_uris);
        assert_eq!(md.image_style, domq::ImageStyle::Keep);
        assert!(run(&["--tokens", "-t"]).tokens);
        assert!(!run(&["--llm"]).tokens);
    }

    #[test]
    fn lint_options() {
        let Ok(Command::Lint(o)) = try_run(&[
            "lint",
            "-q",
            "--format=json",
            "a.html",
            "-",
            "--encoding",
            "latin1",
            "--",
            "-b.html",
        ]) else {
            panic!("not lint");
        };
        assert!(o.quiet && !o.summary);
        assert_eq!(o.format, LintFormat::Json);
        assert_eq!(o.files, ["a.html", "-", "-b.html"]);
        assert_eq!(o.encoding.as_deref(), Some("latin1"));
        assert!(o.levels.is_empty());
        assert!(matches!(try_run(&["lint", "-h"]), Ok(Command::LintHelp)));
        let Ok(Command::Lint(o)) = try_run(&[
            "lint",
            "--allow",
            "heading-order",
            "--deny=implicitly-closed, img-alt",
            "--allow=img-alt",
            "--summary",
        ]) else {
            panic!("not lint");
        };
        assert_eq!(
            o.levels,
            [
                ("heading-order", None),
                ("implicitly-closed", Some(Level::Error)),
                ("img-alt", Some(Level::Error)),
                ("img-alt", None),
            ]
        );
        assert!(o.summary && o.files.is_empty());
        assert!(o.config.is_none() && !o.no_config);
        let Ok(Command::Lint(o)) = try_run(&["lint", "--config=lint.cfg", "a.html"]) else {
            panic!("not lint");
        };
        assert_eq!(
            (o.config.as_deref(), o.files.as_slice()),
            (Some("lint.cfg"), &["a.html".to_string()][..])
        );
        let Ok(Command::Lint(o)) = try_run(&["lint", "--no-config"]) else {
            panic!("not lint");
        };
        assert!(o.no_config && o.config.is_none());
        assert_eq!(
            try_run(&["lint", "--allow", "img-alts"])
                .unwrap_err()
                .message,
            "unknown lint rule 'img-alts' (did you mean 'img-alt'?)"
        );
        for bad in [
            &["lint", "--config", "a", "--no-config"][..],
            &["lint", "--no-config=yes"],
            &["lint", "--config"],
            &["lint", "--format", "xml"],
            &["lint", "-x"],
            &["lint", "--encoding"],
            &["lint", "--encoding", "bogus"],
            &["lint", "--allow", "no-such-rule"],
            &["lint", "--deny", "img-alt,"],
            &["lint", "--deny"],
            &["lint", "--summary=yes"],
        ] {
            assert_eq!(
                try_run(bad).map(|_| ()).map_err(|e| e.help),
                Err("domq lint --help")
            );
        }
        let err = try_run(&["lint", "--encoding", "bogus"]).unwrap_err();
        assert_eq!(
            err.message,
            "unknown or unsupported encoding 'bogus' (supported: utf-8, utf-16le, utf-16be, windows-1252)"
        );
        assert_eq!(err.help, "domq lint --help");
        // Only the first argument names the subcommand.
        assert_eq!(run(&["-c", "lint"]).selector, "lint");
    }

    /// The `--name` words in `help`.
    fn long_flags_in(help: &str) -> std::collections::BTreeSet<&str> {
        help.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter_map(|word| word.strip_prefix("--"))
            .filter(|name| !name.is_empty())
            .collect()
    }

    #[test]
    fn option_tables_match_the_help() {
        let longs: std::collections::BTreeSet<&str> = main_options().map(|o| o.long).collect();
        assert_eq!(long_flags_in(HELP), longs, "FLAGS and HELP disagree");
        let lint: std::collections::BTreeSet<&str> = LINT_OPTIONS.iter().map(|o| o.long).collect();
        assert_eq!(long_flags_in(LINT_HELP), lint, "LINT_OPTIONS and LINT_HELP");
        let diff: std::collections::BTreeSet<&str> = DIFF_OPTIONS.iter().map(|o| o.long).collect();
        assert_eq!(long_flags_in(DIFF_HELP), diff, "DIFF_OPTIONS and DIFF_HELP");
        let llms: std::collections::BTreeSet<&str> = LLMS_OPTIONS.iter().map(|o| o.long).collect();
        assert_eq!(long_flags_in(LLMS_HELP), llms, "LLMS_OPTIONS and LLMS_HELP");
        let mcp: std::collections::BTreeSet<&str> = MCP_OPTIONS.iter().map(|o| o.long).collect();
        // The rest of `domq mcp --help` names the main command's flags too.
        let mcp_section = MCP_HELP
            .split("\nOPTIONS:\n")
            .nth(1)
            .and_then(|rest| rest.split("\n\n").next())
            .unwrap_or_default();
        assert_eq!(long_flags_in(mcp_section), mcp, "MCP_OPTIONS and MCP_HELP");
        let serve: std::collections::BTreeSet<&str> =
            SERVE_OPTIONS.iter().map(|o| o.long).collect();
        let serve_section = SERVE_HELP
            .split("\nOPTIONS:\n")
            .nth(1)
            .and_then(|rest| rest.split("\n\n").next())
            .unwrap_or_default();
        assert_eq!(
            long_flags_in(serve_section),
            serve,
            "SERVE_OPTIONS and SERVE_HELP"
        );
        for (help, opts) in [
            (HELP, main_options().collect::<Vec<_>>()),
            (LINT_HELP, LINT_OPTIONS.iter().collect()),
            (DIFF_HELP, DIFF_OPTIONS.iter().collect()),
            (LLMS_HELP, LLMS_OPTIONS.iter().collect()),
            (MCP_HELP, MCP_OPTIONS.iter().collect()),
            (SERVE_HELP, SERVE_OPTIONS.iter().collect()),
        ] {
            for opt in opts {
                let mut spelled = match opt.short {
                    Some(c) => format!("-{c}, --{}", opt.long),
                    None => format!("    --{}", opt.long),
                };
                if let Some(value) = opt.value {
                    spelled.push_str(&format!(" <{value}>"));
                }
                assert!(help.contains(&spelled), "help lacks {spelled:?}");
            }
        }
        // Every alias names a documented option, and parsing agrees with the
        // table on which options take a value.
        for (alias, long) in ALIASES {
            assert!(Flag::from_long(alias).is_some() && longs.contains(long));
        }
        for (flag, opt) in FLAGS {
            assert_eq!(flag.takes_value(), opt.value.is_some(), "{}", opt.long);
        }
    }

    #[test]
    fn mcp_options() {
        let mcp = |args: &[&str]| {
            let mut all = vec!["mcp"];
            all.extend(args);
            match try_run(&all) {
                Ok(Command::Mcp(opts)) => Ok(opts),
                Ok(other) => panic!("{other:?}"),
                Err(e) => Err(e.to_string()),
            }
        };
        assert_eq!(mcp(&[]), Ok(McpOptions::default()));
        let opts = mcp(&[
            "--max-input-bytes",
            "512K",
            "--max-nodes=2000",
            "--max-depth",
            "64",
            "--max-output-bytes=3MiB",
        ])
        .expect("parses");
        assert_eq!(
            opts,
            McpOptions {
                http: None,
                allow_read: Vec::new(),
                max_input_bytes: 512 << 10,
                max_nodes: 2000,
                max_depth: 64,
                max_output_bytes: 3 << 20,
            }
        );
        for (value, bytes) in [
            ("1048576", Some(1 << 20)),
            ("10M", Some(10 << 20)),
            ("10mb", Some(10 << 20)),
            ("1G", Some(1 << 30)),
            ("0", Some(0)),
            ("k", None),
            ("-1", None),
            ("1.5M", None),
            ("10X", None),
            ("", None),
            ("99999999999999999999G", None),
        ] {
            assert_eq!(size("--max-input-bytes", value).ok(), bytes, "{value}");
        }
        assert_eq!(
            mcp(&["--max-nodes", "many"]),
            Err("--max-nodes takes a whole number, not 'many'".into())
        );
        assert_eq!(
            mcp(&["--max-input-bytes"]),
            Err("option '--max-input-bytes' needs a value".into())
        );
        // --allow-read takes existing directories, canonicalized, in order.
        let here = std::env::current_dir().expect("cwd");
        let opts = mcp(&["--allow-read", ".", "--allow-read=src"]).expect("parses");
        assert_eq!(
            opts.allow_read,
            [
                here.canonicalize().expect("canonical"),
                here.join("src").canonicalize().expect("canonical")
            ]
        );
        let err = mcp(&["--allow-read", "no-such-dir"]).unwrap_err();
        assert!(err.starts_with("--allow-read 'no-such-dir': "), "{err}");
        let err = mcp(&["--allow-read", "Cargo.toml"]).unwrap_err();
        assert_eq!(err, "--allow-read 'Cargo.toml': not a directory");
        // --http and serve's ADDR: a port alone is on 127.0.0.1.
        for (addr, listen) in [
            ("8808", "127.0.0.1:8808"),
            (":0", "127.0.0.1:0"),
            ("0.0.0.0:80", "0.0.0.0:80"),
            ("[::1]:9000", "[::1]:9000"),
            ("localhost:1", "localhost:1"),
        ] {
            assert_eq!(listen_addr(addr).as_deref(), Ok(listen), "{addr}");
            let opts = mcp(&["--http", addr]).expect("parses");
            assert_eq!(opts.http.as_deref(), Some(listen));
        }
        for bad in ["", "localhost", "host:", "1:2:x", "99999"] {
            assert!(listen_addr(bad).is_err(), "{bad}");
        }
        let serve = |args: &[&str]| {
            let mut all = vec!["serve"];
            all.extend(args);
            match try_run(&all) {
                Ok(Command::Serve(opts)) => Ok(opts),
                Ok(other) => panic!("{other:?}"),
                Err(e) => Err((e.to_string(), e.help)),
            }
        };
        assert_eq!(
            serve(&[]).map(|o| o.http),
            Ok(Some(DEFAULT_SERVE_ADDR.to_string()))
        );
        let opts = serve(&["9000", "--max-nodes", "5"]).expect("parses");
        assert_eq!(
            (opts.http.as_deref(), opts.max_nodes),
            (Some("127.0.0.1:9000"), 5)
        );
        assert_eq!(
            serve(&["1", "2"]),
            Err((
                "unexpected argument '2' (domq serve takes one ADDR)".to_string(),
                "domq serve --help"
            ))
        );
        assert_eq!(
            serve(&["--http", "1"]),
            Err((
                "unknown serve option '--http'".to_string(),
                "domq serve --help"
            ))
        );
        assert!(matches!(try_run(&["serve", "-h"]), Ok(Command::ServeHelp)));
        // The help states the defaults.
        let d = McpOptions::default();
        assert_eq!((d.max_input_bytes, d.max_output_bytes), (10 << 20, 1 << 20));
        assert_eq!((d.max_nodes, d.max_depth), (1_000_000, 512));
        for default in ["(default 10M;", "1000000)", "512);", "(default 1M)"] {
            assert!(MCP_HELP.contains(default), "{default}");
        }
    }

    #[test]
    fn edit_distances() {
        for (a, b, d) in [
            ("", "", 0),
            ("json", "json", 0),
            ("", "abc", 3),
            ("mardown", "markdown", 1),
            ("jsno", "json", 1),
            ("mian", "main", 1),
            ("txet", "text", 1),
            ("kitten", "sitting", 3),
            ("ca", "abc", 3),
            ("héllo", "hello", 1),
        ] {
            assert_eq!(edit_distance(a, b), d, "{a} {b}");
            assert_eq!(edit_distance(b, a), d, "{b} {a}");
        }
    }

    #[test]
    fn diff_options() {
        let Ok(Command::Diff(o)) = try_run(&["diff", "-j", "--comments", "a.html", "-"]) else {
            panic!("not diff");
        };
        assert_eq!((o.a.as_str(), o.b.as_str()), ("a.html", "-"));
        assert!(o.json && o.comments && !o.brief);
        let Ok(Command::Diff(o)) =
            try_run(&["diff", "--brief", "--encoding=latin1", "--", "-a", "b"])
        else {
            panic!("not diff");
        };
        assert_eq!((o.a.as_str(), o.b.as_str()), ("-a", "b"));
        assert!(o.brief);
        assert_eq!(o.encoding.as_deref(), Some("latin1"));
        assert!(matches!(
            try_run(&["diff", "--help"]),
            Ok(Command::DiffHelp)
        ));
        for (args, message) in [
            (
                &["diff", "a"][..],
                "domq diff compares two documents, A and B (got 1)",
            ),
            (
                &["diff", "a", "b", "c"],
                "domq diff compares two documents, A and B (got 3)",
            ),
            (
                &["diff", "-", "-"],
                "only one of A and B can be '-' (stdin)",
            ),
            (
                &["diff", "-j", "-q", "a", "b"],
                "--json and --brief cannot be combined",
            ),
            (
                &["diff", "--jsno", "a", "b"],
                "unknown diff option '--jsno' (did you mean '--json'?)",
            ),
            (
                &["diff", "--encoding", "bogus", "a", "b"],
                "unknown or unsupported encoding 'bogus' (supported: utf-8, utf-16le, utf-16be, windows-1252)",
            ),
            (
                &["diff", "--json=1", "a", "b"],
                "option '--json' takes no value",
            ),
        ] {
            let err = try_run(args).unwrap_err();
            assert_eq!(err.to_string(), message, "{args:?}");
            assert_eq!(err.help, "domq diff --help");
        }
        // An element named <diff> is still reachable.
        assert_eq!(run(&["--", "diff"]).selector, "diff");
    }

    #[test]
    fn llms_txt_options() {
        let Ok(Command::LlmsTxt(o)) = try_run(&[
            "llms-txt",
            "public",
            "-b",
            "https://example.com/docs",
            "--exclude=blog/tags",
            "--exclude",
            "404.html",
            "--optional",
            "blog",
            "-o",
            "out",
            "--title=Docs",
            "index.html",
            "guide/**",
        ]) else {
            panic!("not llms-txt");
        };
        assert_eq!(o.dir, "public");
        assert_eq!(o.pages, ["index.html", "guide/**"]);
        assert_eq!(o.base_url.as_deref(), Some("https://example.com/docs"));
        assert_eq!(o.exclude, ["blog/tags", "404.html"]);
        assert_eq!(o.optional, ["blog"]);
        assert_eq!(o.output.as_deref(), Some("out"));
        assert_eq!((o.title.as_deref(), o.description), (Some("Docs"), None));
        assert!(matches!(
            try_run(&["llms-txt", "-h"]),
            Ok(Command::LlmsHelp)
        ));
        for (args, message) in [
            (
                &["llms-txt"][..],
                "domq llms-txt needs a DIR: the built site",
            ),
            (
                &["llms-txt", "public", "-b", "/docs"],
                "--base-url must be an absolute URL (scheme://…)",
            ),
            (
                &["llms-txt", "public", "--title"],
                "option '--title' needs a value",
            ),
            (
                &["llms-txt", "public", "--exlude", "x"],
                "unknown llms-txt option '--exlude' (did you mean '--exclude'?)",
            ),
        ] {
            let err = try_run(args).unwrap_err();
            assert_eq!(err.to_string(), message, "{args:?}");
            assert_eq!(err.help, "domq llms-txt --help");
        }
    }

    #[test]
    fn did_you_mean_for_unknown_options() {
        let message = |args: &[&str]| try_run(args).unwrap_err().to_string();
        for (args, expected) in [
            (
                &["--mardown"][..],
                "unknown option '--mardown' (did you mean '--markdown'?)",
            ),
            (
                &["--jsno"],
                "unknown option '--jsno' (did you mean '--json'?)",
            ),
            (
                &["--exit-staus", "p"],
                "unknown option '--exit-staus' (did you mean '--exit-status'?)",
            ),
            (
                &["--markdown-link=footer"],
                "unknown option '--markdown-link' (did you mean '--markdown-links'?)",
            ),
            // An unambiguous abbreviation.
            (
                &["--extr"],
                "unknown option '--extr' (did you mean '--extract'?)",
            ),
            (
                &["--remov", "nav"],
                "unknown option '--remov' (did you mean '--remove-nodes'?)",
            ),
            // Nothing close, or several equally close.
            (&["--verbose"], "unknown option '--verbose'"),
            (&["--mark"], "unknown option '--mark'"),
            (&["--x"], "unknown option '--x'"),
            // A subcommand written as an option.
            (
                &["--lint"],
                "unknown option '--lint' (did you mean 'domq lint'?)",
            ),
            // A long option with one dash, which would otherwise read as a
            // bundle of short ones (`-t -e xt`, `-o utput`).
            (
                &["-text"],
                "unknown option '-text' (did you mean '--text'?)",
            ),
            (
                &["-output"],
                "unknown option '-output' (did you mean '--output'?)",
            ),
            (&["-jsno"], "unknown option '-s' (did you mean '--json'?)"),
            (&["-x"], "unknown option '-x'"),
            (
                &["lint", "--fromat", "json"],
                "unknown lint option '--fromat' (did you mean '--format'?)",
            ),
            (
                &["lint", "--quite"],
                "unknown lint option '--quite' (did you mean '--quiet'?)",
            ),
            (&["lint", "-x"], "unknown lint option '-x'"),
            (
                &["mcp", "--hlep"],
                "unknown mcp option '--hlep' (did you mean '--help'?)",
            ),
            (&["mcp", "--port"], "unknown mcp option '--port'"),
            (
                &["mcp", "--max-node", "5"],
                "unknown mcp option '--max-node' (did you mean '--max-nodes'?)",
            ),
            (
                &["mcp", "page.html"],
                "unexpected argument 'page.html' (domq mcp takes options only)",
            ),
        ] {
            assert_eq!(message(args), expected, "{args:?}");
        }
        // Bundles and attached values still work.
        assert_eq!(run(&["-ahref"]).attribute.as_deref(), Some("href"));
        assert_eq!(run(&["-tw1", "p"]).mode, Mode::Text);
    }

    #[test]
    fn subcommand_typos_are_suggested_when_there_is_no_input() {
        let hint = |args: &[&str]| {
            let cmd = try_run(args).expect("parses");
            terminal_input_hint(&cmd, true).map(|e| e.to_string())
        };
        for (word, cmd) in [("lnit", "lint"), ("lnt", "lint"), ("mpc", "mcp")] {
            let Command::Run(opts) = try_run(&[word]).expect("parses") else {
                panic!("{word} is a selector");
            };
            assert_eq!(opts.selector, word);
            assert_eq!(opts.command_typo, Some(cmd), "{word}");
            let hint = hint(&[word]).expect("a hint");
            assert!(
                hint.ends_with(&format!("did you mean 'domq {cmd}'?")),
                "{hint}"
            );
        }
        // Real elements, distant words, and later arguments are selectors.
        for args in [
            &["link"][..],
            &["main"],
            &["map"],
            &["p"],
            &["li"],
            &["-t", "lnt"],
        ] {
            let hint = hint(args).expect("a hint");
            assert!(!hint.contains("did you mean"), "{args:?}: {hint}");
        }
    }

    #[test]
    fn terminal_stdin_gets_a_hint_instead_of_a_hang() {
        let hint = |args: &[&str], tty: bool| {
            let cmd = try_run(args).expect("parses");
            terminal_input_hint(&cmd, tty).map(|e| e.help)
        };
        // Reading stdin implicitly: a hint on a terminal, never on a pipe.
        for args in [&["p"][..], &[], &["-t", "h1"], &["--meta"]] {
            assert_eq!(hint(args, true), Some("domq --help"), "{args:?}");
            assert_eq!(hint(args, false), None, "{args:?}");
        }
        assert_eq!(hint(&["lint"], true), Some("domq lint --help"));
        assert_eq!(hint(&["lint", "-q"], false), None);
        // A named input, or an explicit '-', is not waiting by accident.
        for args in [
            &["-f", "page.html", "p"][..],
            &["-f", "-", "p"],
            &["--filename=-"],
            &["lint", "a.html"],
            &["lint", "-"],
            // These never read input.
            &["--help"],
            &["-V"],
            &["lint", "--help"],
            &["mcp"],
            &["mcp", "--help"],
        ] {
            assert_eq!(hint(args, true), None, "{args:?}");
        }
    }

    #[test]
    fn conflicting_flags() {
        for args in [
            &["--links", "--meta"][..],
            &["-e", "a=h1", "--links"],
            &["-e", "a=h1", "-t"],
            &["-e", "a=h1", "-a", "href"],
            &["--meta", "--csv"],
            &["--meta", "p"],
            &["--links", "-m"],
            &["--csv", "-a", "href"],
            &["-m", "-a", "href"],
            // Two output formats: no silent "last one wins".
            &["-t", "-j"],
            &["-tj"],
            &["-c", "--json"],
            &["--jsonl", "-j"],
            &["--csv", "-c"],
            &["-m", "-t"],
            &["--links", "-t", "--jsonl"],
            &["--meta", "-j", "--jsonl"],
            &["-e", "a=h1", "-j", "--jsonl"],
            &["--llm", "-t"],
            &["--tokens", "-c"],
            &["-c", "--tokens", "--links"],
            &["--region", "content"],
            &["--links", "--region", "main"],
            &["--forms", "--region", "content"],
            &["--fingerprint", "--forms"],
            &["--fingerprint", "--csv"],
            &["--fingerprint", "-a", "href"],
            &["--forms", "--links"],
            &["--forms", "-t"],
            &["--forms", "-m"],
            &["--forms", "--csv"],
            &["--forms", "-a", "action"],
        ] {
            assert!(try_run(args).is_err(), "{args:?}");
        }
        assert_eq!(
            try_run(&["-c", "-j"])
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Err("--count and --json cannot be combined (pick one output format)".into())
        );
    }

    #[test]
    fn chunks_options() {
        let o = run(&["--chunks", "--max-chars", "500", "--main", "article"]);
        assert!(o.chunks && o.main);
        assert_eq!(o.max_chars, Some(500));
        assert_eq!(o.mode, Mode::Html);
        assert_eq!(run(&["--chunks"]).max_chars, None);
        // Markdown options shape the chunks, without picking -m.
        let o = run(&["--chunks", "--markdown-images", "drop"]);
        assert_eq!(
            (o.mode, o.markdown_images.as_deref()),
            (Mode::Html, Some("drop"))
        );
        for args in [
            &["--chunks", "-j"][..],
            &["--chunks", "--jsonl"],
            &["--chunks", "-c"],
        ] {
            assert!(try_run(args).is_ok(), "{args:?}");
        }
        for (args, message) in [
            (&["--max-chars", "10"][..], "--max-chars needs --chunks"),
            (
                &["--chunks", "--max-chars", "0"],
                "--max-chars must be a whole number from 1 to 1000000, not '0'",
            ),
            (
                &["--chunks", "--max-chars=lots"],
                "--max-chars must be a whole number from 1 to 1000000, not 'lots'",
            ),
            (
                &["--chunks", "-t"],
                "--chunks cannot be combined with --text",
            ),
            (
                &["--chunks", "-m"],
                "--chunks cannot be combined with --markdown",
            ),
            (
                &["--chunks", "--links"],
                "--links and --chunks cannot be combined",
            ),
            (
                &["--chunks", "-a", "href"],
                "--chunks cannot be combined with --attribute",
            ),
            (
                &["--chunks", "--markdown-links", "footer"],
                "--markdown-links cannot be combined with --chunks",
            ),
            (
                &["--chunks", "--frontmatter"],
                "--frontmatter cannot be combined with --chunks",
            ),
            (
                &["--chunks", "--frontmatter", "-j"],
                "--frontmatter cannot be combined with --chunks",
            ),
        ] {
            let err = try_run(args).unwrap_err().to_string();
            assert!(err.starts_with(message), "{args:?}: {err}");
        }
    }

    #[test]
    fn compatible_flags() {
        for args in [
            &["-c", "-a", "href"][..],
            &["-j", "-a", "href"],
            &["--jsonl", "-a", "href"],
            &["-t", "-a", "href"],
            &["-p", "-a", "href"],
            &["-j", "-e", "a=h1"],
            &["--jsonl", "-e", "a=h1", "p"],
            &["--links", "-t"],
            &["--links", "-c", "-w", "-1"],
            &["--links", "-j"],
            &["--links", "--jsonl", "nav"],
            &["--meta", "-j"],
            &["--meta", "--jsonl"],
            &["--csv", "-1", "table"],
            &["-1", "-t", "-w", "p"],
            &["-c", "-1"],
            &["-t", "--text"],
            &["-tt"],
            &["-p", "-1"],
            &["--llm", "-m", "--frontmatter"],
            &["--tokens", "--llm"],
            &["--tokens", "-t"],
            &["--tokens", "--meta"],
            &["--tokens", "--links", "-j"],
            &["--links", "--region", "content"],
            &["--links", "--region=PAGINATION", "-j"],
            &["--fingerprint"],
            &["--fingerprint", "-t", "--main"],
            &["--fingerprint", "-j", "article"],
            &["--forms"],
            &["--forms", "-j", "-B"],
            &["--forms", "--jsonl", "main"],
            &["--forms", "-c", "-1", "--main"],
        ] {
            assert!(try_run(args).is_ok(), "{args:?}");
        }
    }
}
