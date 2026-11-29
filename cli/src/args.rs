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
    domq lint [OPTIONS] [FILE]...    (see 'domq lint --help')
    domq mcp                         MCP server for AI agents (see 'domq mcp --help')

    Reads HTML from stdin (or --filename) and prints every element matching
    SELECTOR. Several SELECTOR arguments are joined with spaces. With no
    selector, the whole document is used.

EXAMPLES:
    curl -s https://example.com | domq 'a' -a href
    domq -f page.html -t 'article h2'
    curl -sL https://example.com/post | domq --main --markdown
    domq -e title=h1 -e price=.price -e 'tags=.tag[]' < product.html
    domq '.card' -e name=h2 -e url=a@href --jsonl < list.html
    domq --csv -1 < report.html > report.csv
    domq -c 'img:not([alt])' < page.html
    domq lint index.html docs/*.html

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
        --markdown-links <STYLE>
                                Link style for -m/--markdown: inline (default),
                                reference or footer
        --markdown-images <STYLE>
                                Image style for -m/--markdown: keep (default),
                                alt or drop
        --markdown-drop-data-uris
                                Strip data: URIs in Markdown links and images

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
        --meta                  Print the page metadata (title, description,
                                canonical, OpenGraph, JSON-LD, ...) as JSON
        --outline               Print a semantic outline of landmarks, headings,
                                controls and forms (with --json / --jsonl)

DOCUMENT:
    -r, --remove-nodes <SEL>    Remove nodes matching SEL before selecting
                                (repeatable)
        --main                  Keep only the main content (the article, without
                                navigation, sidebars and footer); on a page with
                                nothing to read, nothing matches
    -b, --base <URL>            Resolve relative href/src/... URLs against URL
    -B, --detect-base           Use the document's <base href>, itself resolved
                                against --base (falls back to --base)

INPUT / OUTPUT:
    -f, --filename <FILE>       Read from FILE instead of stdin ('-' = stdin)
    -o, --output <FILE>         Write to FILE instead of stdout
        --encoding <LABEL>      Decode the input as LABEL: utf-8, utf-16le,
                                utf-16be or windows-1252 (default: detected from
                                a BOM, then <meta charset>, then UTF-8 validity,
                                falling back to windows-1252)

    -h, --help                  Print this help
    -V, --version               Print the version

Selectors: type, .class, #id, [attr op value], descendant/child/sibling
combinators, :nth-child(), :not(), :is(), :has(), :contains(\"text\"), and more.
In --extract SPECs only the last @NAME and a trailing [] are special; write \\@
for a literal @ in a selector.

Exit codes: 0 success (also when nothing matches, unless --exit-status is set),
1 invalid selector, I/O error or no matches with --exit-status, 2 bad usage.
Docs: https://github.com/iamsaquib8/domq
";

pub const MCP_HELP: &str = "\
domq mcp — an MCP server for AI agents, over stdio

USAGE:
    domq mcp

    Speaks the Model Context Protocol on stdin/stdout, so an agent can parse
    and query HTML it already has: the tools take the HTML as an argument and
    never fetch URLs or touch files. Supports protocol 2026-07-28 and the
    handshake-based revisions 2025-11-25 back to 2024-11-05.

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
    lint        accessibility and markup problems, with positions

    markdown and chunks also take links (inline, reference, footer), images
    (keep, alt, drop) and drop_data_uris, like the --markdown-* flags. Chunks
    always write links inline: each chunk must stand alone.

SETUP:
    Claude Code:   claude mcp add domq -- domq mcp
    Codex CLI:     codex mcp add domq -- domq mcp
    JSON config (Claude Desktop, Cursor, VS Code, Windsurf, ...):
        { \"mcpServers\": { \"domq\": { \"command\": \"domq\", \"args\": [\"mcp\"] } } }

    To query an element named <mcp>, write 'domq -- mcp'.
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
    heading-order       warning  a skipped heading level (<h4> after <h2>)
    missing-anchor      warning  an in-page link (href=\"#x\") to no id or <a
                                 name> (#, #top, #/routes and pages with a
                                 <base href> are not checked)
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

    Content in a hidden or aria-hidden=true element needs no name or alt and
    is not part of the heading order; <template> content has its own ids and
    heading order (references may still point into or out of it). An
    aria-labelledby names an element only when one of its ids exists.

OPTIONS:
        --format <FORMAT>       text (default); json: one JSON array of
                                {file, line, column, level, rule, message}; or
                                sarif: a SARIF 2.1.0 log, for GitHub code
                                scanning (github/codeql-action/upload-sarif)
    -q, --quiet                 Do not print notes
        --allow <RULE>          Do not report RULE (repeatable; or a comma-
                                separated list of rules)
        --deny <RULE>           Report RULE as an error, so that it fails the
                                run (repeatable; or a comma-separated list);
                                the last --allow or --deny of a rule wins
        --summary               Print the summary in every format, also when
                                nothing is found
        --encoding <LABEL>      Decode the input as LABEL (see 'domq --help')
    -h, --help                  Print this help

EXIT CODES:
    0  no errors or warnings (notes do not count)
    1  errors or warnings found (after --allow and --deny)
    2  bad usage, a FILE could not be read, or a directory or pattern has no
       files (the other FILEs are still checked)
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
    pub meta: bool,
    pub outline: bool,
    pub remove: Vec<String>,
    pub main: bool,
    pub base: Option<String>,
    pub detect_base: bool,
    pub input: Option<String>,
    pub output: Option<String>,
    pub encoding: Option<String>,
    pub markdown_links: Option<String>,
    pub markdown_images: Option<String>,
    pub markdown_drop_data_uris: bool,
}

impl Options {
    /// Build [`domq::MarkdownOptions`] from CLI flags.
    pub fn markdown_options(&self) -> domq::MarkdownOptions {
        let mut mo = domq::MarkdownOptions::default();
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
        mo.drop_data_uris = self.markdown_drop_data_uris;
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
}

#[derive(Debug)]
pub enum Command {
    Run(Options),
    Lint(LintOptions),
    Mcp,
    Help,
    LintHelp,
    McpHelp,
    Version,
}

impl Command {
    /// Whether the command reads its input from stdin without having been
    /// told to: no input file was named (an explicit `-` asks for stdin).
    /// `domq mcp` speaks its protocol on stdin, so it is not "input" here.
    pub fn reads_stdin_implicitly(&self) -> bool {
        match self {
            Command::Run(opts) => opts.input.is_none(),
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
    Some(match cmd {
        Command::Lint(_) => ArgError::lint(
            "no input: name the files to check or pipe HTML in ('-' reads the terminal)".into(),
        ),
        _ => ArgError::new(
            "no input: pipe HTML in or use -f FILE ('-f -' reads the terminal)".into(),
        ),
    })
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

    fn mcp(message: String) -> ArgError {
        ArgError {
            message,
            help: "domq mcp --help",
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
        Some("mcp") => return parse_mcp(args.into_iter().skip(1)),
        _ => {}
    }

    let mut opts = Options::default();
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
            let flag = Flag::from_long(name)
                .ok_or_else(|| ArgError::new(format!("unknown option '--{name}'")))?;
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
            // One or more bundled short flags: `-tw`, `-ahref`, `-a href`.
            let chars = arg.char_indices().skip(1);
            for (i, c) in chars {
                let flag = Flag::from_short(c)
                    .ok_or_else(|| ArgError::new(format!("unknown option '-{c}'")))?;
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
    Ok(Command::Run(opts))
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
                        .ok_or_else(|| ArgError::lint(format!("unknown lint rule '{rule}'")))?;
                    opts.levels.push((rule.name, level));
                }
            }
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
                return Err(ArgError::lint(format!("unknown lint option '{arg}'")));
            }
            _ => opts.files.push(arg),
        }
    }
    Ok(Command::Lint(opts))
}

/// Parse the arguments after `mcp`: only `--help`.
fn parse_mcp(mut args: impl Iterator<Item = String>) -> Result<Command, ArgError> {
    match args.next().as_deref() {
        None => Ok(Command::Mcp),
        Some("-h" | "--help") => Ok(Command::McpHelp),
        Some(arg) => Err(ArgError::mcp(format!(
            "unexpected argument '{arg}' (domq mcp takes no options)"
        ))),
    }
}

/// Reject flag combinations that have no sensible meaning.
fn validate(opts: &mut Options) -> Result<(), ArgError> {
    let err = |msg: String| Err(ArgError::new(msg));
    let markdown_option = [
        (opts.markdown_links.is_some(), "--markdown-links"),
        (opts.markdown_images.is_some(), "--markdown-images"),
        (opts.markdown_drop_data_uris, "--markdown-drop-data-uris"),
    ]
    .into_iter()
    .find_map(|(set, flag)| set.then_some(flag));
    if let Some(flag) = markdown_option {
        match opts.mode {
            Mode::Html => opts.mode = Mode::Markdown,
            Mode::Markdown => {}
            mode => return err(format!("{flag} needs -m/--markdown (got {})", mode.flag())),
        }
    }
    let tasks: Vec<&str> = [
        (!opts.extract.is_empty(), "--extract"),
        (opts.links, "--links"),
        (opts.meta, "--meta"),
        (opts.outline, "--outline"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    if let [a, b, ..] = tasks.as_slice() {
        return err(format!("{a} and {b} cannot be combined"));
    }
    if let Some(&task) = tasks.first() {
        if opts.attribute.is_some() {
            return err(format!("{task} cannot be combined with --attribute"));
        }
        let fits = match opts.mode {
            Mode::Html | Mode::Json | Mode::Jsonl => true,
            // Links and outline are text lines (`-t` is the default) and countable.
            Mode::Text | Mode::Count => opts.links || opts.outline,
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
    }
    if matches!(opts.mode, Mode::Csv | Mode::Markdown) && opts.attribute.is_some() {
        return err(format!(
            "{} cannot be combined with --attribute",
            opts.mode.flag()
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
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
    Meta,
    Outline,
    Remove,
    Main,
    Base,
    DetectBase,
    Filename,
    Output,
    Encoding,
    MarkdownLinks,
    MarkdownImages,
    MarkdownDropDataUris,
    Help,
    Version,
}

impl Flag {
    fn from_long(name: &str) -> Option<Flag> {
        Some(match name {
            "attribute" => Flag::Attribute,
            "text" => Flag::Text,
            "markdown" => Flag::Markdown,
            "json" => Flag::Json,
            "jsonl" => Flag::Jsonl,
            "csv" => Flag::Csv,
            "count" => Flag::Count,
            "pretty" => Flag::Pretty,
            "first" => Flag::First,
            "ignore-whitespace" => Flag::IgnoreWhitespace,
            "exit-status" => Flag::ExitStatus,
            "extract" => Flag::Extract,
            "links" => Flag::Links,
            "meta" => Flag::Meta,
            "outline" => Flag::Outline,
            "remove-nodes" | "remove" => Flag::Remove,
            "main" => Flag::Main,
            "base" => Flag::Base,
            "detect-base" => Flag::DetectBase,
            "filename" | "file" => Flag::Filename,
            "output" => Flag::Output,
            "encoding" => Flag::Encoding,
            "markdown-links" => Flag::MarkdownLinks,
            "markdown-images" => Flag::MarkdownImages,
            "markdown-drop-data-uris" => Flag::MarkdownDropDataUris,
            "help" => Flag::Help,
            "version" => Flag::Version,
            _ => return None,
        })
    }

    fn from_short(c: char) -> Option<Flag> {
        Some(match c {
            'a' => Flag::Attribute,
            't' => Flag::Text,
            'm' => Flag::Markdown,
            'j' => Flag::Json,
            'c' => Flag::Count,
            'p' => Flag::Pretty,
            '1' => Flag::First,
            'w' => Flag::IgnoreWhitespace,
            'e' => Flag::Extract,
            'r' => Flag::Remove,
            'b' => Flag::Base,
            'B' => Flag::DetectBase,
            'f' => Flag::Filename,
            'o' => Flag::Output,
            'h' => Flag::Help,
            'V' => Flag::Version,
            _ => return None,
        })
    }

    fn takes_value(self) -> bool {
        matches!(
            self,
            Flag::Attribute
                | Flag::Extract
                | Flag::Remove
                | Flag::Base
                | Flag::Filename
                | Flag::Output
                | Flag::Encoding
                | Flag::MarkdownLinks
                | Flag::MarkdownImages
        )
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
        Flag::Filename => opts.input = Some(value),
        Flag::Output => opts.output = Some(value),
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
        Flag::Outline => {
            opts.outline = true;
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
            Ok(Command::Run(o)) => o,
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
        for bad in [
            &["lint", "--format", "xml"][..],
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
        ] {
            assert!(try_run(args).is_ok(), "{args:?}");
        }
    }
}
