//! `domq` — query HTML from the command line with CSS selectors.
//!
//! A thin, zero-dependency wrapper over the `domq` library. Flags mirror
//! `htmlq` where they overlap; see `domq --help`.

#![warn(clippy::print_stderr)]

macro_rules! warn {
    ($($arg:tt)*) => {
        $crate::emit_warn(format_args!($($arg)*))
    };
}

mod args;
mod completions;
mod cursor;
mod diff;
mod extract;
mod files;
mod hash;
mod hints;
mod http;
mod json;
mod links;
mod lint;
mod llms;
mod manpage;
mod mcp;
mod pretty;
mod sandbox;

use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::process::ExitCode;

use domq::{Dom, NodeId, NodeRef, Selector};

use args::{Command, Mode, Options};
use hints::Use;

/// Write a message to stderr, ignoring any write failure (such as a closed
/// pipe).
pub(crate) fn emit_warn(args: std::fmt::Arguments<'_>) {
    let mut stderr = io::stderr().lock();
    let _ = stderr
        .write_fmt(args)
        .and_then(|()| stderr.write_all(b"\n"))
        .and_then(|()| stderr.flush());
}

struct Output {
    text: String,
    matched: bool,
}

fn main() -> ExitCode {
    let command = args::parse(std::env::args_os().skip(1)).and_then(|cmd| {
        match args::terminal_input_hint(&cmd, io::stdin().is_terminal()) {
            Some(hint) => Err(hint),
            None => Ok(cmd),
        }
    });
    let opts = match command {
        Ok(Command::Run(opts)) => opts,
        Ok(Command::Lint(opts)) => {
            let outcome = lint::run(&opts);
            return match write_output(None, &outcome.report) {
                Ok(()) => {
                    if let Some(summary) = &outcome.summary {
                        warn!("{summary}");
                    }
                    ExitCode::from(outcome.code)
                }
                Err(e) => {
                    warn!("domq: {e}");
                    ExitCode::from(2)
                }
            };
        }
        Ok(Command::Diff(opts)) => {
            return match diff::run(&opts) {
                Ok(outcome) => match write_output(None, &outcome.output) {
                    Ok(()) => ExitCode::from(outcome.code),
                    Err(e) => {
                        warn!("domq: {e}");
                        ExitCode::from(2)
                    }
                },
                Err(e) => {
                    warn!("domq: {e}");
                    ExitCode::from(2)
                }
            };
        }
        Ok(Command::LlmsTxt(opts)) => {
            let outcome = llms::run(&opts);
            for message in &outcome.messages {
                warn!("domq: {message}");
            }
            return ExitCode::from(outcome.code);
        }
        Ok(Command::Mcp(opts)) => {
            return match &opts.http {
                Some(addr) => http::serve(addr, &opts, http::App::Mcp),
                None => mcp::serve(&opts),
            };
        }
        Ok(Command::Serve(opts)) => {
            let addr = opts.http.as_deref().unwrap_or(args::DEFAULT_SERVE_ADDR);
            return http::serve(addr, &opts, http::App::Rest);
        }
        Ok(Command::Completions(shell)) => return emit(None, &completions::script(shell)),
        Ok(Command::Man) => return emit(None, &manpage::render()),
        Ok(Command::Help) => return emit(None, args::HELP),
        Ok(Command::LintHelp) => return emit(None, args::LINT_HELP),
        Ok(Command::DiffHelp) => return emit(None, args::DIFF_HELP),
        Ok(Command::LlmsHelp) => return emit(None, args::LLMS_HELP),
        Ok(Command::McpHelp) => return emit(None, args::MCP_HELP),
        Ok(Command::ServeHelp) => return emit(None, args::SERVE_HELP),
        Ok(Command::Version) => {
            return emit(None, &format!("domq {}\n", env!("CARGO_PKG_VERSION")));
        }
        Err(e) => {
            warn!("domq: {e}\nTry '{}' for more information.", e.help);
            return ExitCode::from(2);
        }
    };
    // A selector that does not compile fails the same way for every input:
    // say so once, before reading any.
    if let Err(e) = check_selectors(&opts) {
        warn!("domq: {e}");
        return ExitCode::FAILURE;
    }
    let paths: Vec<Option<&str>> = match opts.inputs.as_slice() {
        [] => vec![None],
        inputs => inputs.iter().map(|p| Some(p.as_str())).collect(),
    };
    let several = paths.len() > 1;
    let mut outputs: Vec<(&str, Output)> = Vec::new();
    let mut failed = false;
    let mut doubtful = false;
    for path in paths {
        // An unreadable file is reported, and the others still run.
        match read_input(path, opts.encoding.as_deref())
            .and_then(|html| run(&html, &opts))
            .map(|(out, low)| (tokens_output(out, &opts), low))
        {
            Ok((out, low)) => {
                if let (Some(confidence), Some(min)) = (low, opts.min_confidence) {
                    warn!(
                        "domq: {}: reader mode's confidence {confidence:.2} is below --min-confidence {min}",
                        input_name(path)
                    );
                    doubtful = true;
                }
                outputs.push((input_name(path), out));
            }
            Err(e) => {
                warn!("domq: {e}");
                failed = true;
            }
        }
    }
    if outputs.is_empty() && failed {
        return ExitCode::FAILURE;
    }
    let matched = outputs.iter().any(|(_, out)| out.matched);
    let text = match outputs.as_slice() {
        [(_, out)] if !several => out.text.clone(),
        _ => combine(&outputs, &opts),
    };
    match write_output(opts.output.as_deref(), &text) {
        Ok(()) if failed || doubtful || (opts.exit_status && !matched) => ExitCode::FAILURE,
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            warn!("domq: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Compile every selector the options hold, for their errors.
fn check_selectors(opts: &Options) -> Result<(), String> {
    for remove in &opts.remove {
        compile_for(remove, Some(Use::Remove))?;
    }
    if !opts.selector.is_empty() {
        compile_for(&opts.selector, Some(Use::Query))?;
    }
    extract::compile_with(&opts.extract, |s| compile_for(s, Some(Use::Field)))?;
    Ok(())
}

/// An input's name in `FILE:` prefixes and `"file"` fields.
fn input_name(path: Option<&str>) -> &str {
    match path {
        None | Some("-") => "<stdin>",
        Some(path) => path,
    }
}

/// How an input's output is laid out, which decides how the outputs of
/// several inputs are told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// Lines of text (HTML, `-t`, `-m`, `-a`, `--links`, `--outline`,
    /// `-c`): each line starts with `FILE:`, as in `grep`.
    Lines,
    /// One JSON value per line: each gets a `"file"` field.
    JsonLines,
    /// One JSON value: each goes in a `{"file", "matches"}` object, in one
    /// array.
    Json,
    /// CSV: each record gets a first column with the file name.
    Csv,
}

impl Layout {
    fn of(opts: &Options) -> Layout {
        match opts.mode {
            Mode::Csv => Layout::Csv,
            Mode::Json => Layout::Json,
            Mode::Jsonl => Layout::JsonLines,
            Mode::Count => Layout::Lines,
            // `--meta` prints one object, `--chunks` and `--forms` JSON
            // Lines, and `-e` one object or (with a SELECTOR) an array of
            // them.
            _ if opts.meta || opts.article || opts.chunks || opts.forms => Layout::JsonLines,
            _ if !opts.extract.is_empty() && opts.selector.is_empty() => Layout::JsonLines,
            _ if !opts.extract.is_empty() => Layout::Json,
            Mode::Html | Mode::Text | Mode::Markdown => Layout::Lines,
        }
    }
}

/// The outputs of several inputs as one: told apart by file name (see
/// [`Layout`]), or with `--no-filename` one after another as they are.
fn combine(outputs: &[(&str, Output)], opts: &Options) -> String {
    let layout = Layout::of(opts);
    if opts.no_filename {
        // Markdown documents and CSV tables keep a blank line between them,
        // as within one input.
        let gap = match (layout, opts.mode) {
            (Layout::Csv, _) => "\r\n",
            (_, Mode::Markdown) => "\n",
            _ => "",
        };
        let texts: Vec<&str> = outputs
            .iter()
            .map(|(_, out)| out.text.as_str())
            .filter(|text| !text.is_empty())
            .collect();
        return texts.join(gap);
    }
    match layout {
        Layout::Lines => outputs
            .iter()
            .flat_map(|(name, out)| {
                out.text
                    .split_inclusive('\n')
                    .map(move |line| format!("{name}:{line}"))
            })
            .collect(),
        Layout::JsonLines => outputs
            .iter()
            .flat_map(|(name, out)| {
                let file = json::string(name);
                out.text
                    .lines()
                    .filter(|line| !line.is_empty())
                    .map(move |line| with_file(line, &file))
            })
            .collect(),
        Layout::Json => {
            let items = outputs.iter().map(|(name, out)| {
                let value = out.text.trim_end();
                let mut obj = json::Object::default();
                obj.field("file", &json::string(name))
                    .field("matches", if value.is_empty() { "null" } else { value });
                obj.finish()
            });
            format!("{}\n", json::array(items))
        }
        Layout::Csv => {
            let tables: Vec<String> = outputs
                .iter()
                .filter(|(_, out)| !out.text.is_empty())
                .map(|(name, out)| csv_with_file(&out.text, name))
                .collect();
            tables.join("\r\n")
        }
    }
}

/// One line of JSON Lines output with a `"file"` field (`file`, as JSON)
/// first: added to an object (unless it already has a top-level `"file"` key),
/// or around any other value (or colliding object) as `"value"`.
fn with_file(line: &str, file: &str) -> String {
    match line.strip_prefix('{') {
        Some(rest) if rest.trim_start().starts_with('}') => format!("{{\"file\":{file}}}\n"),
        Some(rest) if !has_top_level_file_key(rest) => format!("{{\"file\":{file},{rest}\n"),
        _ => format!("{{\"file\":{file},\"value\":{line}}}\n"),
    }
}

/// Whether the body of a JSON object (after its opening `{`) has a top-level
/// `"file"` key.
fn has_top_level_file_key(rest: &str) -> bool {
    let bytes = rest.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut expect_key = true;
    while let Some(&b) = bytes.get(i) {
        if expect_key && depth == 0 {
            if b.is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if b == b'"' {
                i += 1;
                let start = i;
                while let Some(&c) = bytes.get(i) {
                    if c == b'\\' {
                        i += 2;
                        continue;
                    }
                    if c == b'"' {
                        break;
                    }
                    i += 1;
                }
                let is_file = bytes.get(start..i) == Some(b"file");
                i += 1;
                while bytes.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                if is_file && bytes.get(i) == Some(&b':') {
                    return true;
                }
                expect_key = false;
                continue;
            }
            expect_key = false;
        }
        match b {
            b'"' => {
                i += 1;
                while let Some(&c) = bytes.get(i) {
                    if c == b'\\' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    if c == b'"' {
                        break;
                    }
                }
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            b',' if depth == 0 => expect_key = true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// `csv` with a first column holding `file` in every record. Blank lines
/// (between tables) stay blank, and line breaks inside quoted fields are not
/// record ends.
fn csv_with_file(csv: &str, file: &str) -> String {
    let cell = domq::to_csv([[file]]);
    let cell = cell.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(csv.len() + csv.len() / 4);
    let (mut record_start, mut quoted) = (true, false);
    for c in csv.chars() {
        if record_start && c != '\r' && c != '\n' {
            out.push_str(cell);
            out.push(',');
        }
        record_start = false;
        out.push(c);
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => record_start = true,
            '\r' if !quoted => record_start = true,
            _ => {}
        }
    }
    out
}

/// The output for one input's HTML, and reader mode's confidence when
/// `--min-confidence` is set and it is below that.
fn run(html: &str, opts: &Options) -> Result<(Output, Option<f64>), String> {
    let mut dom = domq::parse(html);

    for remove in &opts.remove {
        let sel = compile_for(remove, Some(Use::Remove))?;
        let ids: Vec<_> = dom.select(&sel).map(|n| n.id()).collect();
        for id in ids {
            dom.remove(id);
        }
    }

    let base = base_url(&dom, opts);
    if let Some(base) = &base {
        absolutize(&mut dom, base, opts);
    }
    if opts.strip_tracking {
        dom.strip_tracking_params();
    }

    if opts.meta {
        // Page-level, so read before `--main` narrows the document.
        let text = meta_output(&dom, base.as_deref());
        return Ok((
            Output {
                text,
                matched: true,
            },
            None,
        ));
    }
    // `--article` and `--min-confidence`: reader mode, before `--main`
    // narrows the document.
    let mut low = None;
    if opts.article || opts.min_confidence.is_some() {
        let article = dom.article();
        let confidence = article.as_ref().map_or(0.0, |a| a.confidence);
        low = opts
            .min_confidence
            .filter(|min| confidence < *min)
            .map(|_| confidence);
        if opts.article {
            return Ok((article_output(&dom, article.as_ref(), opts), low));
        }
    }
    let frontmatter = opts.frontmatter.then(|| metadata(&dom, base.as_deref()));
    let has_main = !opts.main || narrow_to_main(&mut dom);
    let mut out = query(&dom, base.as_deref(), opts)?;
    if let Some(meta) = frontmatter {
        out.text = with_newline(meta.to_markdown_document(&out.text));
    }
    // Without main content, nothing matches: the output is that of an empty
    // document.
    out.matched &= has_main;
    Ok((out, low))
}

/// `--article`: [`Dom::article`] as one JSON object (`null` when the page
/// has nothing to read), its content as Markdown.
fn article_output(dom: &Dom, article: Option<&domq::Article<'_>>, opts: &Options) -> Output {
    let Some(a) = article else {
        return Output {
            text: "null\n".into(),
            matched: false,
        };
    };
    let md = opts.markdown_options();
    let markdown = match a.node {
        Some(node) => node.to_markdown_with(&md),
        None => dom.to_markdown_with(&md),
    };
    let opt = |v: &Option<String>| json::opt_string(v.as_deref());
    let mut obj = json::Object::default();
    obj.field("title", &opt(&a.title))
        .field("byline", &opt(&a.byline))
        .field("published", &opt(&a.published))
        .field("excerpt", &opt(&a.excerpt))
        .field("lang", &opt(&a.lang))
        .field("site_name", &opt(&a.metadata.site_name))
        .field("word_count", &a.word_count.to_string())
        .field("reading_minutes", &a.reading_minutes.to_string())
        .field("confidence", &format!("{:.3}", a.confidence))
        .field(
            "readable",
            if a.is_probably_readable() {
                "true"
            } else {
                "false"
            },
        )
        .field("reasons", &json::string_array(a.reasons.iter().copied()))
        .field("markdown", &json::string(&markdown));
    Output {
        text: format!("{}\n", obj.finish()),
        matched: true,
    }
}

/// `--tokens`: [`domq::estimated_tokens`] of the output, instead of it.
fn tokens_output(mut out: Output, opts: &Options) -> Output {
    if opts.tokens {
        let tokens = domq::estimated_tokens(out.text.trim_end_matches('\n'));
        out.text = format!("{tokens}\n");
    }
    out
}

/// `--main`: make the main content element the document's only top-level
/// node. In place, rather than re-parsing its HTML, so nothing is parsed
/// twice and `source_range`s still point into the input. When the document
/// itself holds the content (paragraphs at the top level, with no element
/// around them), it is kept whole. Without main content (a links-only or
/// empty page), the document is emptied. Returns whether there was any.
fn narrow_to_main(dom: &mut Dom) -> bool {
    let main = dom.main_content().map(|m| m.id());
    if main.is_none() && dom.has_main_content() {
        return true;
    }
    if let (Some(main), Some(first)) = (main, dom.root().map(|r| r.id())) {
        // Out of its parent, to the top level (a no-op if it is `first`).
        dom.insert_before(first, main);
    }
    let others: Vec<NodeId> = dom
        .roots()
        .map(|n| n.id())
        .filter(|&id| Some(id) != main)
        .collect();
    for id in others {
        dom.remove(id);
    }
    main.is_some()
}

/// The output for the selector and output flags, over `dom` as `run` left it.
fn query(dom: &Dom, base: Option<&str>, opts: &Options) -> Result<Output, String> {
    let scope = match opts.selector.as_str() {
        "" => None,
        s => Some(compile_for(s, Some(Use::Query))?),
    };
    if !opts.extract.is_empty() {
        return extract_output(dom, scope.as_ref(), opts);
    }
    if opts.links {
        return Ok(links_output(dom, scope.as_ref(), base, opts));
    }
    if opts.outline {
        return Ok(outline_output(dom, scope.as_ref(), opts));
    }
    if opts.forms {
        return Ok(forms_output(dom, scope.as_ref(), base, opts));
    }
    if opts.fingerprint {
        return Ok(fingerprint_output(dom, scope.as_ref(), opts));
    }
    if opts.chunks {
        return Ok(chunks_output(dom, scope.as_ref(), base, opts));
    }

    let selector = match (scope, &opts.attribute, opts.mode) {
        (Some(sel), _, _) => Some(sel),
        (None, _, Mode::Csv) => Some(compile("table")?),
        (None, Some(_), _) | (None, None, Mode::Count) => Some(compile("*")?),
        (None, None, _) => None,
    };

    let Some(selector) = selector else {
        return Ok(Output {
            text: document_output(dom, base, opts),
            matched: true,
        });
    };
    let matches: Vec<NodeRef<'_>> = dom.select(&selector).collect();
    if opts.mode == Mode::Csv {
        return Ok(csv_output(&matches, opts.first));
    }
    Ok(match_output(&matches, base, opts))
}

fn markdown_options_with_base(opts: &Options, base: Option<&str>) -> domq::MarkdownOptions {
    let mut md = opts.markdown_options();
    if md.base_url.is_none() {
        md.base_url = base.map(str::to_owned);
    }
    md
}

/// Output for the whole document (no selector given).
fn document_output(dom: &Dom, base: Option<&str>, opts: &Options) -> String {
    let out = match opts.mode {
        Mode::Html if opts.pretty => {
            let mut out = String::new();
            pretty::write(dom.roots(), &mut out);
            return out;
        }
        Mode::Html => dom.to_html(),
        Mode::Text => dom.to_text_with(&opts.text_options()),
        Mode::Markdown => dom.to_markdown_with(&markdown_options_with_base(opts, base)),
        Mode::Json | Mode::Jsonl => dom.to_json(),
        // Both always have a selector (see `run`).
        Mode::Count | Mode::Csv => String::new(),
    };
    with_newline(out)
}

/// Output for a list of selected elements.
fn match_output(matches: &[NodeRef<'_>], base: Option<&str>, opts: &Options) -> Output {
    if let Some(name) = &opts.attribute {
        let mut values: Vec<&str> = matches
            .iter()
            .filter_map(|m| m.attr(name))
            .filter(|v| !(opts.ignore_whitespace && v.trim().is_empty()))
            .collect();
        if opts.first {
            values.truncate(1);
        }
        let matched = !values.is_empty();
        let text = match opts.mode {
            Mode::Count => format!("{}\n", values.len()),
            Mode::Json => format!("{}\n", json::string_array(values)),
            Mode::Jsonl => lines(values.iter().map(|v| json::string(v)), "\n"),
            _ => lines(values.iter().map(|v| v.to_string()), "\n"),
        };
        return Output { text, matched };
    }
    let (text, matched) = match opts.mode {
        Mode::Count => {
            let count = if opts.ignore_whitespace {
                matches
                    .iter()
                    .filter(|m| !m.to_text().trim().is_empty())
                    .take(if opts.first { 1 } else { usize::MAX })
                    .count()
            } else if opts.first {
                matches.len().min(1)
            } else {
                matches.len()
            };
            (format!("{count}\n"), count > 0)
        }
        Mode::Text => {
            let text_opts = opts.text_options();
            let mut values: Vec<String> =
                non_blank(matches.iter().map(|m| m.to_text_with(&text_opts)), opts).collect();
            if opts.first {
                values.truncate(1);
            }
            let matched = !values.is_empty();
            (lines(values.into_iter(), "\n"), matched)
        }
        Mode::Markdown => {
            let md_opts = markdown_options_with_base(opts, base);
            let mut values: Vec<String> =
                non_blank(matches.iter().map(|m| m.to_markdown_with(&md_opts)), opts).collect();
            if opts.first {
                values.truncate(1);
            }
            let matched = !values.is_empty();
            (lines(values.into_iter(), "\n\n"), matched)
        }
        _ => {
            let selected = if opts.first {
                &matches[..matches.len().min(1)]
            } else {
                matches
            };
            let matched = !selected.is_empty();
            let text = match opts.mode {
                Mode::Json => format!("{}\n", json::array(selected.iter().map(|m| m.to_json()))),
                Mode::Jsonl => lines(selected.iter().map(|m| m.to_json()), "\n"),
                Mode::Html if opts.pretty => {
                    let mut out = String::new();
                    for m in selected {
                        pretty::write([*m], &mut out);
                    }
                    out
                }
                Mode::Html | Mode::Csv => lines(selected.iter().map(|m| m.to_html()), "\n"),
                // Handled above.
                Mode::Count | Mode::Text | Mode::Markdown => String::new(),
            };
            (text, matched)
        }
    };
    Output { text, matched }
}

/// `--csv`: each matched `<table>` with rows as RFC 4180 CSV, separated by a
/// blank line. For non-table matches, the outermost tables inside them are used.
fn csv_output(matches: &[NodeRef<'_>], first: bool) -> Output {
    let tables: Vec<String> = matched_tables(matches)
        .into_iter()
        .map(|t| t.table_rows())
        .filter(|rows| !rows.is_empty())
        .take(if first { 1 } else { usize::MAX })
        .map(domq::to_csv)
        .collect();
    Output {
        matched: !tables.is_empty(),
        text: tables.join("\r\n"),
    }
}

/// The tables to extract from a list of matched elements: for each element,
/// the element itself if it is a `<table>`, or the outermost `<table>`s
/// inside it in document order.
pub(crate) fn matched_tables<'a>(matches: &[NodeRef<'a>]) -> Vec<NodeRef<'a>> {
    let mut tables = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &m in matches {
        for table in outermost_tables(m) {
            if seen.insert(table.id()) {
                tables.push(table);
            }
        }
    }
    tables
}

/// The element itself if it is a `<table>`, or every outermost `<table>` descendant.
/// Does not descend into nested `<table>`s.
fn outermost_tables<'a>(node: NodeRef<'a>) -> Vec<NodeRef<'a>> {
    if node.tag_name() == Some("table") {
        return vec![node];
    }
    let mut tables = Vec::new();
    let mut stack: Vec<NodeRef<'a>> = node.child_elements().collect();
    stack.reverse();
    while let Some(current) = stack.pop() {
        if current.tag_name() == Some("table") {
            tables.push(current);
        } else {
            let mut children: Vec<_> = current.child_elements().collect();
            children.reverse();
            stack.extend(children);
        }
    }
    tables
}

/// `-e`: one object, or one per match of the scope selector. It matched when
/// some field (of some object) has a value: one that is not `null` or `[]`.
fn extract_output(dom: &Dom, scope: Option<&Selector>, opts: &Options) -> Result<Output, String> {
    let fields = extract::compile_with(&opts.extract, |s| compile_for(s, Some(Use::Field)))?;
    let ws = opts.ignore_whitespace;
    let Some(scope) = scope else {
        let (object, matched) = extract::object(dom, &fields, ws);
        return Ok(Output {
            text: format!("{object}\n"),
            matched,
        });
    };
    let mut scopes: Vec<NodeRef<'_>> = dom.select(scope).collect();
    if opts.first {
        scopes.truncate(1);
    }
    let (objects, matched) = extract::scoped_objects(dom, &scopes, &fields, ws);
    let objects = objects.into_iter();
    Ok(Output {
        text: if opts.mode == Mode::Jsonl {
            lines(objects, "\n")
        } else {
            format!("{}\n", json::array(objects))
        },
        matched,
    })
}

/// `--links`: every link (inside a match of `scope`, if given), its URL
/// resolved as `--base`/`-B` say — so with neither, URLs print as written.
/// With `-w`, links without text are skipped.
fn links_output(dom: &Dom, scope: Option<&Selector>, base: Option<&str>, opts: &Options) -> Output {
    let inside = scope.map(|sel| inside_matches(dom, sel));
    let in_scope = |node: NodeRef<'_>| {
        inside
            .as_ref()
            .is_none_or(|marks| marks.get(node.id().index()).copied().unwrap_or(false))
    };
    // `--region`: the links of one region of the page.
    let all: Vec<domq::Link<'_>> = match &opts.region {
        Some(region) => dom
            .link_regions(None)
            .into_iter()
            .filter(|(_, r)| r.as_str() == region)
            .map(|(link, _)| link)
            .collect(),
        None => dom.links(None),
    };
    let mut links: Vec<(String, String)> = all
        .into_iter()
        .filter(|l| in_scope(l.node))
        .filter(|l| !(opts.ignore_whitespace && l.text.trim().is_empty()))
        .map(|l| (domq::resolve_url(base.unwrap_or(""), l.href), l.text))
        .collect();
    if opts.first {
        links.truncate(1);
    }
    let object = |(url, text): &(String, String)| {
        let mut obj = json::Object::default();
        obj.field("url", &json::string(url))
            .field("text", &json::string(text));
        obj.finish()
    };
    let matched = !links.is_empty();
    let text = match opts.mode {
        Mode::Count => format!("{}\n", links.len()),
        Mode::Json => format!("{}\n", json::array(links.iter().map(object))),
        Mode::Jsonl => lines(links.iter().map(object), "\n"),
        _ => lines(
            links
                .iter()
                .map(|(url, text)| format!("{}\t{}", one_field(url), one_field(text))),
            "\n",
        ),
    };
    Output { text, matched }
}

/// `--forms`: every form (inside a match of `scope`, if given) as JSON, its
/// URLs resolved as `--base`/`-B` say, as for `--links`: with neither, an
/// action prints as written.
fn forms_output(dom: &Dom, scope: Option<&Selector>, base: Option<&str>, opts: &Options) -> Output {
    let inside = scope.map(|sel| inside_matches(dom, sel));
    // An empty action submits to the page itself: `--base`.
    let resolve = |url: &str| match url.trim() {
        "" => opts
            .base
            .as_deref()
            .map(|page| domq::resolve_url(page, ""))
            .unwrap_or_default(),
        _ => domq::resolve_url(base.unwrap_or(""), url),
    };
    let mut forms: Vec<domq::Form<'_>> = dom
        .forms(None)
        .into_iter()
        .filter(|f| {
            inside
                .as_ref()
                .is_none_or(|marks| marks.get(f.node.id().index()).copied().unwrap_or(false))
        })
        .collect();
    if opts.first {
        forms.truncate(1);
    }
    for form in &mut forms {
        form.action = resolve(form.node.attr("action").unwrap_or(""));
        for button in &mut form.submit_buttons {
            button.action = button.node.attr("formaction").map(resolve);
        }
    }
    let matched = !forms.is_empty();
    let text = match opts.mode {
        Mode::Count => format!("{}\n", forms.len()),
        Mode::Json => format!("{}\n", json::array(forms.iter().map(form_json))),
        _ => lines(forms.iter().map(form_json), "\n"),
    };
    Output { text, matched }
}

/// `--fingerprint`: [`Dom::fingerprint`] of the page, or `domq::simhash` of
/// each match's text, as 16 hex digits (JSON strings with `-j`/`--jsonl`:
/// a 64-bit number does not survive JSON in JavaScript).
fn fingerprint_output(dom: &Dom, scope: Option<&Selector>, opts: &Options) -> Output {
    let mut prints: Vec<String> = match scope {
        None => vec![format!("{:016x}", dom.fingerprint())],
        Some(sel) => dom
            .select(sel)
            .map(|m| format!("{:016x}", domq::simhash(&m.to_text())))
            .collect(),
    };
    if opts.first {
        prints.truncate(1);
    }
    let matched = !prints.is_empty();
    let text = match opts.mode {
        Mode::Count => format!("{}\n", prints.len()),
        Mode::Json => format!(
            "{}\n",
            json::string_array(prints.iter().map(String::as_str))
        ),
        Mode::Jsonl => lines(prints.iter().map(|p| json::string(p)), "\n"),
        _ => lines(prints.into_iter(), "\n"),
    };
    Output { text, matched }
}

/// A form as `--forms` and the MCP `forms` tool give it.
pub(crate) fn form_json(form: &domq::Form<'_>) -> String {
    let fields = form.fields.iter().map(|f| {
        let mut field = json::Object::default();
        field
            .field("name", &json::opt_string(f.name))
            .field("type", &json::string(f.kind))
            .field("label", &json::opt_string(f.label.as_deref()))
            .field("value", &json::string(&f.value))
            .field("required", &f.required.to_string())
            .field("disabled", &f.disabled.to_string())
            .field("readonly", &f.readonly.to_string());
        if matches!(f.kind, "checkbox" | "radio") {
            field.field("checked", &f.checked.to_string());
        }
        if f.kind.starts_with("select") {
            let options = f.options.iter().map(|o| {
                let mut option = json::Object::default();
                option
                    .field("value", &json::string(&o.value))
                    .field("label", &json::string(&o.label))
                    .field("selected", &o.selected.to_string())
                    .field("disabled", &o.disabled.to_string());
                option.finish()
            });
            field.field("options", &json::array(options));
        }
        field.finish()
    });
    let buttons = form.submit_buttons.iter().map(|b| {
        let mut button = json::Object::default();
        button
            .field("name", &json::opt_string(b.name))
            .field("value", &json::opt_string(b.value))
            .field("label", &json::string(&b.label))
            .field("action", &json::opt_string(b.action.as_deref()))
            .field("method", &json::opt_string(b.method))
            .field("disabled", &b.disabled.to_string());
        button.finish()
    });
    let mut out = json::Object::default();
    out.field("action", &json::string(&form.action))
        .field("method", &json::string(form.method))
        .field("enctype", &json::string(form.enctype))
        .field("id", &json::opt_string(form.node.attr("id")))
        .field("name", &json::opt_string(form.node.attr("name")))
        .field("fields", &json::array(fields))
        .field("submit_buttons", &json::array(buttons));
    out.finish()
}

/// The outline of every match of `sel`, renumbered from 1. Matches inside
/// another match are skipped, so nested matches (`div` on nested `<div>`s)
/// list each control once instead of once per enclosing match.
pub(crate) fn scoped_outline(dom: &Dom, sel: &Selector) -> domq::PageOutline {
    let mut marks = vec![false; dom.len()];
    let matches: Vec<_> = dom.select(sel).collect();
    for m in &matches {
        if let Some(mark) = marks.get_mut(m.id().index()) {
            *mark = true;
        }
    }
    // Parents come before their children in `nodes()`, so one pass marks
    // everything inside a match.
    for node in dom.nodes() {
        let parent_inside = node
            .parent()
            .is_some_and(|p| marks.get(p.id().index()).copied().unwrap_or(false));
        if let Some(mark) = marks.get_mut(node.id().index()) {
            *mark |= parent_inside;
        }
    }
    let mut combined = domq::PageOutline::default();
    for m in matches {
        let nested = m
            .parent()
            .is_some_and(|p| marks.get(p.id().index()).copied().unwrap_or(false));
        if !nested {
            combined.nodes.extend(m.outline().nodes);
        }
    }
    for (i, node) in combined.nodes.iter_mut().enumerate() {
        node.ref_id = i + 1;
    }
    combined
}

fn outline_output(dom: &Dom, scope: Option<&Selector>, opts: &Options) -> Output {
    let mut outline = match scope {
        Some(sel) => scoped_outline(dom, sel),
        None => dom.outline(),
    };
    if opts.first {
        outline.nodes.truncate(1);
    }
    let matched = !outline.nodes.is_empty();
    let text = match opts.mode {
        Mode::Count => format!("{}\n", outline.nodes.len()),
        Mode::Json => with_newline(outline.to_json()),
        Mode::Jsonl => {
            let mut out = String::new();
            for node in &outline.nodes {
                out.push_str(&node.to_json());
                out.push('\n');
            }
            out
        }
        _ => with_newline(outline.to_text()),
    };
    Output { text, matched }
}

/// `--chunks`: the document's Markdown (or each match's) in chunks of at
/// most `--max-chars` characters, as JSON Lines, a JSON array (`-j`) or a
/// count (`-c`).
fn chunks_output(
    dom: &Dom,
    scope: Option<&Selector>,
    base: Option<&str>,
    opts: &Options,
) -> Output {
    let max_chars = opts.max_chars.unwrap_or(args::DEFAULT_CHUNK_CHARS);
    let md = markdown_options_with_base(opts, base);
    let mut chunks: Vec<domq::Chunk> = match scope {
        None => dom.to_markdown_chunks_with(max_chars, &md),
        Some(sel) => dom
            .select(sel)
            .flat_map(|m| m.to_markdown_chunks_with(max_chars, &md))
            .collect(),
    };
    if opts.ignore_whitespace {
        chunks.retain(|c| !c.markdown.trim().is_empty());
    }
    if opts.first {
        chunks.truncate(1);
    }
    let matched = !chunks.is_empty();
    let text = match opts.mode {
        Mode::Count => format!("{}\n", chunks.len()),
        Mode::Json => format!("{}\n", json::array(chunks.iter().map(chunk_json))),
        _ => lines(chunks.iter().map(chunk_json), "\n"),
    };
    Output { text, matched }
}

/// A chunk as the MCP `chunks` tool and `--chunks` give it:
/// `{"context", "heading_path", "markdown"}`.
pub(crate) fn chunk_json(chunk: &domq::Chunk) -> String {
    let mut item = json::Object::default();
    item.field("context", &json::string(&chunk.context()))
        .field(
            "heading_path",
            &json::string_array(chunk.heading_path.iter().map(String::as_str)),
        )
        .field("markdown", &json::string(&chunk.markdown))
        .field(
            "estimated_tokens",
            &domq::estimated_tokens(&chunk.markdown).to_string(),
        );
    item.finish()
}

/// Which nodes are a match of `sel` or inside one, indexed by
/// `NodeId::index()`: one pass in document order, where parents come before
/// their children (rather than a walk up the ancestors of every node, which
/// is quadratic in deep documents).
fn inside_matches(dom: &Dom, sel: &Selector) -> Vec<bool> {
    let mut marks = vec![false; dom.len()];
    for m in dom.select(sel) {
        if let Some(mark) = marks.get_mut(m.id().index()) {
            *mark = true;
        }
    }
    for node in dom.nodes() {
        let parent_inside = node
            .parent()
            .is_some_and(|p| marks.get(p.id().index()).copied().unwrap_or(false));
        if let Some(mark) = marks.get_mut(node.id().index()) {
            *mark |= parent_inside;
        }
    }
    marks
}

/// `s` with tabs and line breaks turned into spaces, for one TSV field.
fn one_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// `--meta`: [`meta_json`] on one line.
fn meta_output(dom: &Dom, base: Option<&str>) -> String {
    format!("{}\n", meta_json(dom, base))
}

/// [`Dom::metadata`], with `canonical`, `image` and `feeds` made absolute
/// when there is a base URL.
pub(crate) fn metadata(dom: &Dom, base: Option<&str>) -> domq::Metadata {
    let mut m = dom.metadata();
    if let Some(base) = base {
        for url in [&mut m.canonical, &mut m.image].into_iter().flatten() {
            *url = domq::resolve_url(base, url);
        }
        for url in &mut m.feeds {
            *url = domq::resolve_url(base, url);
        }
    }
    m
}

/// [`metadata`] as a JSON object, keys as in the library's `serde` form.
fn meta_json(dom: &Dom, base: Option<&str>) -> String {
    let m = metadata(dom, base);
    let opt = |v: &Option<String>| json::opt_string(v.as_deref());
    let pairs = |v: &[(String, String)]| {
        json::array(
            v.iter()
                .map(|(k, v)| json::string_array([k.as_str(), v.as_str()])),
        )
    };
    let mut obj = json::Object::default();
    obj.field("title", &opt(&m.title))
        .field("description", &opt(&m.description))
        .field("canonical", &opt(&m.canonical))
        .field("lang", &opt(&m.lang))
        .field("site_name", &opt(&m.site_name))
        .field("image", &opt(&m.image))
        .field("author", &opt(&m.author))
        .field("published", &opt(&m.published))
        .field(
            "keywords",
            &json::string_array(m.keywords.iter().map(String::as_str)),
        )
        .field("og", &pairs(&m.og))
        .field("twitter", &pairs(&m.twitter))
        .field(
            "json_ld",
            &json::string_array(m.json_ld.iter().map(String::as_str)),
        )
        .field(
            "feeds",
            &json::string_array(m.feeds.iter().map(String::as_str)),
        );
    obj.finish()
}

/// Drop blank outputs when `--ignore-whitespace` is set.
fn non_blank<'o>(
    items: impl Iterator<Item = String> + 'o,
    opts: &'o Options,
) -> impl Iterator<Item = String> + 'o {
    items.filter(move |s| !(opts.ignore_whitespace && s.trim().is_empty()))
}

fn lines(items: impl Iterator<Item = String>, sep: &str) -> String {
    with_newline(items.collect::<Vec<_>>().join(sep))
}

fn with_newline(mut s: String) -> String {
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Parse a selector, turning errors into a message that points at the problem.
fn compile(selector: &str) -> Result<Selector, String> {
    compile_for(selector, None)
}

/// [`compile`], adding a hint line to the error when the selector is
/// written for another tool (jQuery, Scrapy, XPath) and used as `usage`.
fn compile_for(selector: &str, usage: Option<Use>) -> Result<Selector, String> {
    Selector::parse(selector).map_err(|e| {
        let col = selector
            .get(..e.position())
            .map_or(0, |s| s.chars().count());
        let mut message = format!(
            "invalid selector: {}\n  {selector}\n  {}^",
            e.message(),
            " ".repeat(col)
        );
        if let Some(hint) = usage.and_then(|u| hints::hint(selector, e.position(), u)) {
            message.push_str("\nhint: ");
            message.push_str(&hint);
        }
        message
    })
}

/// The base URL to resolve links against: `<base href>` (with `-B`), resolved
/// against `--base` when both are present.
fn base_url(dom: &Dom, opts: &Options) -> Option<String> {
    if opts.detect_base {
        dom.base_url(opts.base.as_deref())
    } else {
        opts.base.clone()
    }
}

/// Make every URL in the document absolute (the attributes
/// [`Dom::rewrite_urls`] lists), against `base` as [`base_url`] found it.
///
/// With `-B` the page's `<base href>` counts, and is itself resolved against
/// the document's URL (`--base`) rather than against itself, as
/// [`Dom::absolutize_urls`] does. With `-b` alone every URL resolves against
/// `--base`, `<base href>` included.
fn absolutize(dom: &mut Dom, base: &str, opts: &Options) {
    if opts.detect_base {
        dom.absolutize_urls(opts.base.as_deref());
    } else {
        dom.rewrite_urls(|url| Some(domq::resolve_url(base, url)));
    }
}

/// Read the input and decode it (see `encoding.rs`).
fn read_input(path: Option<&str>, encoding: Option<&str>) -> Result<String, String> {
    let bytes = match path {
        None | Some("-") => {
            let mut buf = Vec::new();
            io::stdin()
                .read_to_end(&mut buf)
                .map_err(|e| format!("reading stdin: {e}"))?;
            buf
        }
        Some(p) => fs::read(p).map_err(|e| format!("reading {p}: {e}"))?,
    };
    let decoded = domq::decode_with(&bytes, encoding);
    if let Some(warning) = &decoded.warning {
        let name = match path {
            None | Some("-") => "<stdin>",
            Some(p) => p,
        };
        warn!("domq: warning: {name}: {warning}");
    }
    Ok(decoded.text)
}

/// Write `out` to a file or stdout. A closed pipe (`domq … | head`) is not
/// an error.
fn write_output(path: Option<&str>, out: &str) -> Result<(), String> {
    match path {
        Some(p) if p != "-" => fs::write(p, out).map_err(|e| format!("writing {p}: {e}")),
        _ => {
            let mut stdout = io::stdout().lock();
            match stdout
                .write_all(out.as_bytes())
                .and_then(|()| stdout.flush())
            {
                Err(e) if !is_closed_pipe(&e) => Err(format!("writing: {e}")),
                _ => Ok(()),
            }
        }
    }
}

/// [`write_output`], as the exit code.
fn emit(path: Option<&str>, out: &str) -> ExitCode {
    match write_output(path, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            warn!("domq: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether a stdout write failed because the reader went away.
#[cfg(not(target_os = "wasi"))]
fn is_closed_pipe(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::BrokenPipe
}

/// Whether a stdout write failed because the reader went away. wasmtime
/// reports a closed pipe as `EIO` (WASI errno 29) rather than `EPIPE`.
#[cfg(target_os = "wasi")]
fn is_closed_pipe(e: &io::Error) -> bool {
    const WASI_EIO: i32 = 29;
    e.kind() == io::ErrorKind::BrokenPipe || e.raw_os_error() == Some(WASI_EIO)
}
