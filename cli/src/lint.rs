//! `domq lint`: fast HTML checks with `file:line:col` positions.
//!
//! One parse and a few linear passes per file: element checks walk the tree
//! once in document order (accessible names are computed bottom-up, so nested
//! links cannot make it quadratic), and positions come from a
//! [`domq::LineIndex`]: one scan over the source, then a binary search per
//! finding.
//!
//! Recovered parse errors are all reported, but classified with the source
//! ranges of the elements they closed: omitting an *optional* end tag
//! (`<li>a<li>b`, `<p>a</div>`) is valid HTML and only a note, while a
//! required one (`<div>` never closed, `<b><i>x</b>`) is a warning.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

use domq::{Dom, ErrorKind, LineIndex, NodeKind, NodeRef, ParseError};

use crate::args::{LintFormat, LintOptions};
use crate::json;
use crate::links::Site;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    /// Reported, but does not fail the run.
    Note,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note => "note",
        }
    }
}

/// A lint rule: its name, the level it reports at, and what it finds.
pub struct Rule {
    pub name: &'static str,
    pub level: Level,
    pub summary: &'static str,
}

/// Every rule [`check`] can report, in the order `domq lint --help` lists
/// them.
pub const RULES: &[Rule] = &[
    Rule {
        name: "img-alt",
        level: Level::Error,
        summary: "An <img> without alt, or an <input type=image> without alt text or an accessible name",
    },
    Rule {
        name: "empty-link",
        level: Level::Error,
        summary: "An <a href> or <area href> without text or an accessible name",
    },
    Rule {
        name: "empty-button",
        level: Level::Error,
        summary: "A <button> or <input type=button> without text or an accessible name",
    },
    Rule {
        name: "duplicate-id",
        level: Level::Error,
        summary: "An id that is already used",
    },
    Rule {
        name: "missing-id-ref",
        level: Level::Error,
        summary: "An aria-labelledby, aria-describedby or <label for> naming an id that no element has",
    },
    Rule {
        name: "html-lang",
        level: Level::Error,
        summary: "An <html> without a lang attribute, or with one that is no language tag",
    },
    Rule {
        name: "missing-title",
        level: Level::Error,
        summary: "A document (with <html>, <head> or a doctype) without a <title>, or with an empty one",
    },
    Rule {
        name: "form-label",
        level: Level::Error,
        summary: "An <input>, <select> or <textarea> without a label or accessible name",
    },
    Rule {
        name: "iframe-title",
        level: Level::Error,
        summary: "An <iframe> or <frame> without a title or accessible name",
    },
    Rule {
        name: "nested-interactive",
        level: Level::Error,
        summary: "A link, button, form control or element with tabindex inside an <a href> or <button>",
    },
    Rule {
        name: "invalid-role",
        level: Level::Error,
        summary: "A role attribute with no valid ARIA role",
    },
    Rule {
        name: "invalid-aria-attr",
        level: Level::Error,
        summary: "An aria-* attribute that ARIA does not define",
    },
    Rule {
        name: "broken-link",
        level: Level::Error,
        summary: "A relative href, src, srcset, poster or data URL to a file that does not exist",
    },
    Rule {
        name: "heading-order",
        level: Level::Warning,
        summary: "A skipped heading level",
    },
    Rule {
        name: "missing-anchor",
        level: Level::Warning,
        summary: "An in-page link (href=\"#x\") to no id or <a name>",
    },
    Rule {
        name: "positive-tabindex",
        level: Level::Warning,
        summary: "A tabindex above 0, which changes the focus order",
    },
    Rule {
        name: "table-header",
        level: Level::Warning,
        summary: "A table of two or more rows and columns without header cells",
    },
    Rule {
        name: "deprecated-element",
        level: Level::Warning,
        summary: "An obsolete element such as <center>, <font> or <marquee>",
    },
    Rule {
        name: "unclosed-element",
        level: Level::Warning,
        summary: "An element whose required end tag is missing",
    },
    Rule {
        name: "mismatched-end-tag",
        level: Level::Warning,
        summary: "An end tag that also closed elements whose end tag is required",
    },
    Rule {
        name: "stray-end-tag",
        level: Level::Warning,
        summary: "An end tag with no matching open element",
    },
    Rule {
        name: "unterminated-tag",
        level: Level::Warning,
        summary: "A tag that is never closed with >",
    },
    Rule {
        name: "unterminated-comment",
        level: Level::Warning,
        summary: "A comment that is never closed with -->",
    },
    Rule {
        name: "unterminated-cdata",
        level: Level::Warning,
        summary: "A CDATA section that is never closed with ]]>",
    },
    Rule {
        name: "unexpected-eof",
        level: Level::Warning,
        summary: "Input that ends in the middle of a tag or attribute",
    },
    Rule {
        name: "bogus-comment",
        level: Level::Warning,
        summary: "A <! ...> or <? ...> construct read as a comment",
    },
    Rule {
        name: "unexpected-equals-sign",
        level: Level::Warning,
        summary: "An = where an attribute name starts",
    },
    Rule {
        name: "parse-error",
        level: Level::Warning,
        summary: "Other markup the parser had to recover from",
    },
    Rule {
        name: "implicitly-closed",
        level: Level::Note,
        summary: "An omitted optional end tag (valid HTML)",
    },
    Rule {
        name: "unknown-entity",
        level: Level::Note,
        summary: "An &name; or &#... that is not a character reference, left as written",
    },
    Rule {
        name: "missing-semicolon",
        level: Level::Note,
        summary: "A character reference without its ';', decoded anyway",
    },
    Rule {
        name: "img-dimensions",
        level: Level::Note,
        summary: "An <img> without width and height, so the page shifts as it loads",
    },
    Rule {
        name: "button-type",
        level: Level::Note,
        summary: "A <button> in a form without a type, which makes it submit the form",
    },
    Rule {
        name: "target-blank",
        level: Level::Note,
        summary: "A target=_blank link to an http(s) URL without rel=noopener, or with rel=opener",
    },
    Rule {
        name: "unused-suppression",
        level: Level::Note,
        summary: "A domq-disable comment that suppresses nothing, or names an unknown rule",
    },
];

/// The rule called `name`.
pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.name == name)
}

/// The message for a rule name that is not one, with the likely one.
pub fn unknown_rule(name: &str) -> String {
    match closest_rule(name) {
        Some(close) => format!(
            "unknown lint rule '{}' (did you mean '{close}'?)",
            capped(name)
        ),
        None => format!("unknown lint rule '{}'", capped(name)),
    }
}

/// The rule that `name` (which is none) is most likely a typo of.
fn closest_rule(name: &str) -> Option<&'static str> {
    // Long words are no typos, and would make the edit distance slow.
    (name.len() <= 40)
        .then(|| crate::args::closest(&name.to_ascii_lowercase(), RULES.iter().map(|r| r.name)))
        .flatten()
}

/// The name of the configuration file `domq lint` looks for.
pub const CONFIG_FILE: &str = ".domqlint";

/// Rule levels in the order they were set (the last one for a rule wins);
/// `None` turns a rule off.
pub type Levels = Vec<(&'static str, Option<Level>)>;

/// Rule levels from the text of a `.domqlint` file: one `RULE = LEVEL` per
/// line, LEVEL being `off`, `note`, `warning` or `error`; blank lines and
/// `#` comments are skipped. An error names its line (1-based).
pub fn parse_config(text: &str) -> Result<Levels, (usize, String)> {
    let mut levels = Vec::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, level)) = line.split_once('=') else {
            return Err((
                i + 1,
                format!("expected 'RULE = LEVEL', not '{}'", capped(line)),
            ));
        };
        let (name, level) = (name.trim(), level.trim());
        let rule = rule(name).ok_or_else(|| (i + 1, unknown_rule(name)))?;
        let level = match level.to_ascii_lowercase().as_str() {
            "off" => None,
            "note" => Some(Level::Note),
            "warning" => Some(Level::Warning),
            "error" => Some(Level::Error),
            _ => {
                return Err((
                    i + 1,
                    format!(
                        "level must be off, note, warning or error, not '{}'",
                        capped(level)
                    ),
                ));
            }
        };
        levels.push((rule.name, level));
    }
    Ok(levels)
}

/// The rule levels of `--config FILE`, or of the nearest `.domqlint` (none
/// with `--no-config`, or when there is none).
fn config_levels(opts: &LintOptions) -> Result<Levels, String> {
    if opts.no_config {
        return Ok(Vec::new());
    }
    let path = match &opts.config {
        Some(path) => std::path::PathBuf::from(path),
        None => match crate::files::find_upward(CONFIG_FILE) {
            Some(path) => path,
            None => return Ok(Vec::new()),
        },
    };
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    parse_config(&text).map_err(|(line, message)| format!("{}:{line}: {message}", path.display()))
}

/// A finding with its position resolved.
#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub column: usize,
    pub level: Level,
    pub rule: &'static str,
    pub message: String,
}

/// A finding at a byte offset, before positions are resolved.
pub(crate) struct Raw {
    at: usize,
    level: Level,
    rule: &'static str,
    message: String,
    /// A related offset and its label, appended to the message as
    /// "(LABEL LINE:COL)".
    related: Option<(usize, String)>,
}

impl Raw {
    pub(crate) fn new(at: usize, level: Level, rule: &'static str, message: String) -> Raw {
        Raw {
            at,
            level,
            rule,
            message,
            related: None,
        }
    }

    fn related(mut self, at: usize, label: impl Into<String>) -> Raw {
        self.related = Some((at, label.into()));
        self
    }
}

/// What a lint run prints, and its exit code.
pub struct Outcome {
    /// The report, for stdout.
    pub report: String,
    /// The summary line, for stderr once the report is out.
    pub summary: Option<String>,
    pub code: u8,
}

/// The findings in one input, as reported.
struct Checked {
    name: String,
    findings: Vec<Finding>,
}

/// Lint every input.
pub fn run(opts: &LintOptions) -> Outcome {
    // `.domqlint`, then `--allow` / `--deny`: the last one for a rule wins.
    let usage_error = |e: String| {
        warn!("domq: {e}");
        Outcome {
            report: String::new(),
            summary: None,
            code: 2,
        }
    };
    let config = match config_levels(opts) {
        Ok(config) => config,
        Err(e) => return usage_error(e),
    };
    if let Some(root) = opts
        .root
        .as_deref()
        .filter(|root| !Path::new(root).is_dir())
    {
        return usage_error(format!("--root: no directory '{root}'"));
    }
    let mut site = Site::new(opts.root.as_deref(), opts.encoding.as_deref());
    let levels: HashMap<&str, Option<Level>> = config
        .into_iter()
        .chain(opts.levels.iter().copied())
        .collect();
    let stdin = ["-".to_string()];
    let args = if opts.files.is_empty() {
        &stdin[..]
    } else {
        &opts.files[..]
    };
    let mut unreadable = 0;
    let mut files = Vec::new();
    for arg in args {
        if arg == "-" {
            files.push(arg.clone());
            continue;
        }
        let expanded = crate::files::expand(arg);
        for e in &expanded.errors {
            warn!("domq: {e}");
        }
        unreadable += expanded.errors.len();
        files.extend(expanded.files);
    }
    let mut checked = Vec::new();
    for file in &files {
        let name = if file == "-" {
            "<stdin>"
        } else {
            file.as_str()
        };
        let html = match crate::read_input(Some(file), opts.encoding.as_deref()) {
            Ok(html) => html,
            Err(e) => {
                warn!("domq: {e}");
                unreadable += 1;
                continue;
            }
        };
        // Links resolve against a file's location; stdin has none.
        let page = (file != "-").then_some((file.as_str(), &mut site));
        let findings = check_page(&html, page)
            .into_iter()
            .filter_map(|mut f| {
                f.level = levels.get(f.rule).copied().unwrap_or(Some(f.level))?;
                (!opts.quiet || f.level != Level::Note).then_some(f)
            })
            .collect();
        checked.push(Checked {
            name: name.to_string(),
            findings,
        });
    }

    let count = |level| {
        checked
            .iter()
            .flat_map(|c| &c.findings)
            .filter(|f| f.level == level)
            .count()
    };
    let (errors, warnings, notes) = (
        count(Level::Error),
        count(Level::Warning),
        count(Level::Note),
    );
    let report = match opts.format {
        LintFormat::Text => text_report(&checked),
        LintFormat::Json => json_report(&checked),
        LintFormat::Sarif => sarif_report(&checked),
    };
    let reported = errors + warnings + notes + unreadable > 0;
    let summary = (opts.summary || (opts.format == LintFormat::Text && reported)).then(|| {
        let mut counts = vec![plural(errors, "error"), plural(warnings, "warning")];
        if !opts.quiet {
            counts.push(plural(notes, "note"));
        }
        let mut line = format!("{} in {}", counts.join(", "), plural(checked.len(), "file"));
        if unreadable > 0 {
            line.push_str(&format!(
                "; {} could not be checked",
                plural(unreadable, "input")
            ));
        }
        line
    });
    let code = if unreadable > 0 {
        2
    } else if errors + warnings > 0 {
        1
    } else {
        0
    };
    Outcome {
        report,
        summary,
        code,
    }
}

/// `n` and `word`, plural unless `n` is 1.
fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// One `FILE:LINE:COLUMN: LEVEL: MESSAGE [RULE]` line per finding.
fn text_report(checked: &[Checked]) -> String {
    let mut text = String::new();
    for Checked { name, findings } in checked {
        for f in findings {
            text.push_str(&format!(
                "{name}:{}:{}: {}: {} [{}]\n",
                f.line,
                f.column,
                f.level.as_str(),
                f.message,
                f.rule
            ));
        }
    }
    text
}

/// One JSON array of `{file, line, column, level, rule, message}`.
fn json_report(checked: &[Checked]) -> String {
    let objects = checked.iter().flat_map(|Checked { name, findings }| {
        findings.iter().map(move |f| {
            let mut obj = json::Object::default();
            obj.field("file", &json::string(name))
                .field("line", &f.line.to_string())
                .field("column", &f.column.to_string())
                .field("level", &json::string(f.level.as_str()))
                .field("rule", &json::string(f.rule))
                .field("message", &json::string(&f.message));
            obj.finish()
        })
    });
    format!("{}\n", json::array(objects))
}

/// A SARIF 2.1.0 log of one run: the rules, then one result per finding
/// with its file, line and column (in characters, as the text report
/// counts them). For GitHub code scanning (`upload-sarif`) and other tools.
fn sarif_report(checked: &[Checked]) -> String {
    let text = |s: &str| {
        let mut obj = json::Object::default();
        obj.field("text", &json::string(s));
        obj.finish()
    };
    let rules = RULES.iter().map(|r| {
        let mut config = json::Object::default();
        config.field("level", &json::string(r.level.as_str()));
        let mut rule = json::Object::default();
        rule.field("id", &json::string(r.name))
            .field("shortDescription", &text(r.summary))
            .field("defaultConfiguration", &config.finish());
        rule.finish()
    });
    let mut driver = json::Object::default();
    driver
        .field("name", &json::string("domq"))
        .field("version", &json::string(env!("CARGO_PKG_VERSION")))
        .field(
            "informationUri",
            &json::string("https://github.com/iamsaquib8/domq"),
        )
        .field("rules", &json::array(rules));
    let mut tool = json::Object::default();
    tool.field("driver", &driver.finish());

    let results = checked.iter().flat_map(|Checked { name, findings }| {
        let mut artifact = json::Object::default();
        artifact.field("uri", &json::string(&artifact_uri(name)));
        let artifact = artifact.finish();
        findings.iter().map(move |f| {
            let mut region = json::Object::default();
            region
                .field("startLine", &f.line.to_string())
                .field("startColumn", &f.column.to_string());
            let mut physical = json::Object::default();
            physical
                .field("artifactLocation", &artifact)
                .field("region", &region.finish());
            let mut location = json::Object::default();
            location.field("physicalLocation", &physical.finish());
            let mut result = json::Object::default();
            result.field("ruleId", &json::string(f.rule));
            if let Some(index) = RULES.iter().position(|r| r.name == f.rule) {
                result.field("ruleIndex", &index.to_string());
            }
            result
                .field("level", &json::string(f.level.as_str()))
                .field("message", &text(&f.message))
                .field("locations", &json::array([location.finish()]));
            result.finish()
        })
    });
    let mut run = json::Object::default();
    run.field("tool", &tool.finish())
        .field("columnKind", &json::string("unicodeCodePoints"))
        .field("results", &json::array(results));
    let mut log = json::Object::default();
    log.field(
        "$schema",
        &json::string("https://json.schemastore.org/sarif-2.1.0.json"),
    )
    .field("version", &json::string("2.1.0"))
    .field("runs", &json::array([run.finish()]));
    format!("{}\n", log.finish())
}

/// A file name as a SARIF artifact URI: a relative path stays relative
/// (with `/` separators and without a leading `./`), so code scanning
/// resolves it against the checkout; an absolute one becomes a `file://`
/// URI. Characters outside a URI path are percent-encoded.
fn artifact_uri(name: &str) -> String {
    let path = if cfg!(windows) {
        name.replace('\\', "/")
    } else {
        name.to_string()
    };
    let drive = path
        .as_bytes()
        .get(..3)
        .is_some_and(|start| matches!(start, [letter, b':', b'/'] if letter.is_ascii_alphabetic()));
    let (prefix, rest) = if drive {
        ("file:///", path.as_str())
    } else if path.starts_with('/') {
        ("file://", path.as_str())
    } else {
        let mut rest = path.as_str();
        while let Some(tail) = rest.strip_prefix("./") {
            rest = tail.trim_start_matches('/');
        }
        ("", rest)
    };
    let mut uri = prefix.to_string();
    for (i, &b) in rest.as_bytes().iter().enumerate() {
        let keep = b.is_ascii_alphanumeric()
            || b"-._~/!$&'()*+,;=@".contains(&b)
            // A drive's `C:` in a `file:///C:/...` URI.
            || (b == b':' && drive && i == 1);
        if keep {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Every finding in `src`, in document order.
#[cfg(test)]
pub fn check(src: &str) -> Vec<Finding> {
    check_page(src, None)
}

/// Every finding in `src`, in document order; with the name of the file
/// it was read from and the run's [`Site`], also its links to files that do
/// not exist (`broken-link`) and to ids other pages lack.
pub fn check_page(src: &str, file: Option<(&str, &mut Site)>) -> Vec<Finding> {
    check_tree(src, &domq::parse(src), file)
}

/// The findings for `dom`, parsed from `src`.
pub fn check_dom(src: &str, dom: &Dom) -> Vec<Finding> {
    check_tree(src, dom, None)
}

/// The findings for `dom`, parsed from `src`, plus the site checks of
/// [`check_page`] when `file` is given.
fn check_tree(src: &str, dom: &Dom, file: Option<(&str, &mut Site)>) -> Vec<Finding> {
    let order: Vec<NodeRef<'_>> = dom
        .roots()
        .flat_map(|root| std::iter::once(root).chain(root.descendants()))
        .collect();
    let mut raw = Vec::new();
    check_elements(dom, &order, &mut raw);
    check_parse_errors(src, dom, &order, &mut raw);
    if let Some((name, site)) = file {
        site.check(name, &order, &mut raw);
    }
    // Stable: findings at one offset keep their check order.
    raw.sort_by_key(|f| f.at);

    let index = LineIndex::new(src);
    let mut raw = suppress(raw, src, &order, &index);
    raw.sort_by_key(|f| f.at);
    raw.into_iter()
        .map(|f| {
            let (line, column) = index.line_col(f.at);
            let message = match f.related {
                Some((at, label)) => {
                    let (l, c) = index.line_col(at);
                    format!("{} ({label} {l}:{c})", f.message)
                }
                None => f.message,
            };
            Finding {
                line,
                column,
                level: f.level,
                rule: f.rule,
                message,
            }
        })
        .collect()
}

fn start(node: NodeRef<'_>) -> usize {
    node.source_range().map_or(0, |r| r.start)
}

// --- inline suppressions ----------------------------------------------------

/// What a `domq-…` comment does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DirectiveKind {
    /// `domq-disable-next-line`: findings on the line after the comment.
    NextLine,
    /// `domq-disable`: findings from the comment on, up to a `domq-enable`.
    Disable,
    /// `domq-enable`: ends `domq-disable` regions.
    Enable,
}

impl DirectiveKind {
    fn keyword(self) -> &'static str {
        match self {
            DirectiveKind::NextLine => "domq-disable-next-line",
            DirectiveKind::Disable => "domq-disable",
            DirectiveKind::Enable => "domq-enable",
        }
    }
}

/// A `<!-- domq-disable… -->` or `<!-- domq-enable… -->` comment.
struct Directive {
    kind: DirectiveKind,
    /// Where the comment starts and ends.
    at: usize,
    end: usize,
    /// The rules it names; none (and `all`) when it names none.
    rules: Vec<&'static str>,
    all: bool,
    /// Per rule (or once, for `all`), whether it suppressed a finding.
    used: Vec<bool>,
}

impl Directive {
    /// The comment's directive, if it is one: the keyword, then rule names
    /// separated by commas or spaces, then optionally `--` and a reason.
    /// Unknown names are left out, and reported in `out`.
    fn parse(body: &str, at: usize, end: usize, out: &mut Vec<Raw>) -> Option<Directive> {
        let body = body.trim();
        let (kind, rest) = [
            DirectiveKind::NextLine,
            DirectiveKind::Disable,
            DirectiveKind::Enable,
        ]
        .into_iter()
        .find_map(|kind| {
            let rest = body.strip_prefix(kind.keyword())?;
            (rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_whitespace()))
                .then_some((kind, rest))
        })?;
        let names = rest.split_once("--").map_or(rest, |(names, _reason)| names);
        let names: Vec<&str> = names
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|name| !name.is_empty())
            .collect();
        let mut rules = Vec::new();
        let mut unknown = Vec::new();
        for name in &names {
            match rule(name) {
                Some(r) if !rules.contains(&r.name) => rules.push(r.name),
                Some(_) => {}
                None if !unknown.contains(name) => unknown.push(*name),
                None => {}
            }
        }
        if !unknown.is_empty() {
            let message = match unknown.as_slice() {
                [name] => match closest_rule(name) {
                    Some(close) => format!(
                        "{} names unknown rule {:?} (did you mean {close:?}?)",
                        kind.keyword(),
                        capped(name)
                    ),
                    None => format!("{} names unknown rule {:?}", kind.keyword(), capped(name)),
                },
                names => format!("{} names unknown rules {}", kind.keyword(), quoted(names)),
            };
            out.push(Raw::new(at, Level::Note, "unused-suppression", message));
        }
        let all = names.is_empty();
        Some(Directive {
            kind,
            at,
            end,
            used: vec![false; if all { 1 } else { rules.len() }],
            rules,
            all,
        })
    }

    /// Which of its `used` flags a finding of `rule` sets, if it covers it.
    fn slot(&self, rule: &str) -> Option<usize> {
        if self.all {
            Some(0)
        } else {
            self.rules.iter().position(|&r| r == rule)
        }
    }
}

/// `raw` (sorted by offset) without the findings that `domq-disable…`
/// comments suppress, plus an `unused-suppression` note for each comment
/// (or rule named in one) that suppressed nothing or names no rule. One
/// pass over the findings and comments, both in document order.
fn suppress(raw: Vec<Raw>, src: &str, order: &[NodeRef<'_>], index: &LineIndex) -> Vec<Raw> {
    let mut notes = Vec::new();
    let mut directives: Vec<Directive> = order
        .iter()
        .filter_map(|node| {
            let body = node.comment()?;
            let range = node.source_range()?;
            // A real `<!-- -->` comment, not a `<!x>` read as one.
            src.get(range.clone())?.starts_with("<!--").then_some(())?;
            Directive::parse(body, range.start, range.end, &mut notes)
        })
        .collect();
    if directives.is_empty() {
        return raw;
    }
    // `domq-disable-next-line` comments by the line they cover.
    let mut next_line: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, d) in directives.iter().enumerate() {
        if d.kind == DirectiveKind::NextLine {
            let (line, _) = index.line_col(d.end.saturating_sub(1));
            next_line.entry(line + 1).or_default().push(i);
        }
    }

    // The regions open at the current finding: a `domq-disable` of every
    // rule (with the rules enabled again since), and of single rules, each
    // with the directive and the slot it marks as used.
    let mut all: Option<usize> = None;
    let mut enabled_again: HashSet<&str> = HashSet::new();
    let mut off: HashMap<&str, (usize, usize)> = HashMap::new();
    let mut applied = 0;
    let mut kept = Vec::with_capacity(raw.len());
    for f in raw {
        while let Some(d) = directives.get(applied).filter(|d| d.at < f.at) {
            match d.kind {
                DirectiveKind::NextLine => {}
                DirectiveKind::Disable if d.all => {
                    all = Some(applied);
                    enabled_again.clear();
                }
                DirectiveKind::Disable => {
                    for (slot, &rule) in d.rules.iter().enumerate() {
                        off.insert(rule, (applied, slot));
                        enabled_again.remove(rule);
                    }
                }
                DirectiveKind::Enable if d.all => {
                    all = None;
                    enabled_again.clear();
                    off.clear();
                }
                DirectiveKind::Enable => {
                    for &rule in &d.rules {
                        off.remove(rule);
                        if all.is_some() {
                            enabled_again.insert(rule);
                        }
                    }
                }
            }
            applied += 1;
        }
        let (line, _) = index.line_col(f.at);
        let by = next_line
            .get(&line)
            .and_then(|list| {
                list.iter()
                    .find_map(|&d| Some((d, directives.get(d)?.slot(f.rule)?)))
            })
            .or_else(|| off.get(f.rule).copied())
            .or_else(|| {
                all.filter(|_| !enabled_again.contains(f.rule))
                    .map(|d| (d, 0))
            });
        match by.and_then(|(d, slot)| directives.get_mut(d)?.used.get_mut(slot)) {
            Some(used) => *used = true,
            None => kept.push(f),
        }
    }

    for d in &directives {
        if d.kind == DirectiveKind::Enable {
            continue;
        }
        let keyword = d.kind.keyword();
        if d.all {
            if d.used.first() == Some(&false) {
                notes.push(Raw::new(
                    d.at,
                    Level::Note,
                    "unused-suppression",
                    format!("{keyword} suppresses nothing"),
                ));
            }
            continue;
        }
        for (rule, used) in d.rules.iter().zip(&d.used) {
            if !used {
                notes.push(Raw::new(
                    d.at,
                    Level::Note,
                    "unused-suppression",
                    format!("{keyword} {rule} suppresses nothing"),
                ));
            }
        }
    }
    kept.extend(notes);
    kept
}

// --- element checks ---------------------------------------------------------

fn check_elements(dom: &Dom, order: &[NodeRef<'_>], out: &mut Vec<Raw>) {
    let targets = Targets::new(order);

    // Whether each node has (or contains) something that names it: visible
    // text, an image `alt`, an `aria-label`, … — bottom-up, in one pass.
    let mut named = vec![false; dom.len()];
    for node in order.iter().rev() {
        let i = node.id().index();
        let has = named.get(i).copied().unwrap_or(false) || names_itself(*node, &targets);
        if let Some(slot) = named.get_mut(i) {
            *slot = has;
        }
        if has
            && !is_hidden(*node)
            && let Some(slot) = node.parent().and_then(|p| named.get_mut(p.id().index()))
        {
            *slot = true;
        }
    }

    // Per node, top-down: where it is (see `Context`).
    let mut context = vec![Context::top(); dom.len()];
    for node in order {
        let c = node.parent().map_or_else(Context::top, |p| {
            context
                .get(p.id().index())
                .copied()
                .unwrap_or_else(Context::top)
                .inside(p)
        });
        if let Some(slot) = context.get_mut(node.id().index()) {
            *slot = Context {
                hidden: c.hidden || hides_subtree(*node),
                ..c
            };
        }
    }
    let has_base = order.iter().any(|n| {
        n.tag_name() == Some("base")
            && n.has_attr("href")
            && context
                .get(n.id().index())
                .is_none_or(|c| c.scope == DOCUMENT)
    });
    // The ids that a `<label for>` with a name points at.
    let labelled: HashSet<&str> = order
        .iter()
        .filter(|n| n.tag_name() == Some("label") && named.get(n.id().index()) == Some(&true))
        .filter_map(|n| n.attr("for"))
        .collect();
    let base_blank = order.iter().any(|n| {
        n.tag_name() == Some("base")
            && n.attr("target").is_some_and(is_blank_target)
            && context
                .get(n.id().index())
                .is_none_or(|c| c.scope == DOCUMENT)
    });

    let mut ids: HashMap<(usize, &str), usize> = HashMap::new();
    let mut last_heading: HashMap<usize, u8> = HashMap::new();
    let mut document = DocumentParts::default();
    let mut tables: HashMap<usize, Table<'_>> = HashMap::new();
    let mut row_cells: HashMap<usize, usize> = HashMap::new();
    for node in order {
        let i = node.id().index();
        let c = context.get(i).copied().unwrap_or_else(Context::top);
        let in_scope = c.scope;
        if matches!(node.kind(), NodeKind::Doctype(_)) && in_scope == DOCUMENT {
            document.doctype.get_or_insert(*node);
        }
        let Some(tag) = node.tag_name() else {
            continue;
        };
        let at = start(*node);
        // Content nobody sees or hears needs no name, and is no heading.
        if !c.hidden {
            let has_name = named.get(i).copied().unwrap_or(false);
            if let Some((rule, message)) = missing_name(*node, tag, has_name, &targets) {
                out.push(Raw::new(at, Level::Error, rule, message));
            }
            if let Some(message) = missing_label(*node, tag, c, &named, &labelled, &targets) {
                out.push(Raw::new(at, Level::Error, "form-label", message));
            }
            if matches!(tag, "iframe" | "frame") && !has_label(*node, &targets) {
                out.push(Raw::new(
                    at,
                    Level::Error,
                    "iframe-title",
                    format!("<{tag}> has no title"),
                ));
            }
            if tag == "img"
                && let Some(message) = missing_dimensions(*node)
            {
                out.push(Raw::new(at, Level::Note, "img-dimensions", message));
            }
            if let Some(level) = heading_level(tag) {
                if let Some(&prev) = last_heading
                    .get(&in_scope)
                    .filter(|&&prev| level > prev + 1)
                {
                    out.push(Raw::new(
                        at,
                        Level::Warning,
                        "heading-order",
                        format!("heading level skipped: <h{level}> after <h{prev}>"),
                    ));
                }
                last_heading.insert(in_scope, level);
            }
        }
        if let Some(id) = node.attr("id").filter(|id| !id.is_empty()) {
            match ids.entry((in_scope, id)) {
                Entry::Occupied(first) => out.push(
                    Raw::new(
                        at,
                        Level::Error,
                        "duplicate-id",
                        format!("duplicate id {id:?}"),
                    )
                    .related(*first.get(), "first used at"),
                ),
                Entry::Vacant(slot) => {
                    slot.insert(at);
                }
            }
        }
        check_references(*node, tag, &targets, has_base, at, out);
        check_aria(*node, at, out);
        if in_scope == DOCUMENT && !c.foreign {
            match tag {
                "html" => {
                    document.html.get_or_insert(*node);
                    if let Some(message) = missing_lang(*node) {
                        out.push(Raw::new(at, Level::Error, "html-lang", message));
                    }
                }
                "head" => {
                    document.head.get_or_insert(*node);
                }
                "title" => {
                    document.title.get_or_insert(*node);
                }
                _ => {}
            }
        }
        if let Some(outer) = c.interactive
            && is_interactive(*node, tag)
        {
            let outer_tag = outer.tag_name().unwrap_or("a");
            out.push(
                Raw::new(
                    at,
                    Level::Error,
                    "nested-interactive",
                    format!("<{tag}> is inside another interactive element"),
                )
                .related(start(outer), format!("<{outer_tag}> at")),
            );
        }
        if let Some(n) = node.attr("tabindex").and_then(parse_integer)
            && n > 0
        {
            out.push(Raw::new(
                at,
                Level::Warning,
                "positive-tabindex",
                format!("tabindex={n} moves this element ahead in the focus order (use 0 or -1)"),
            ));
        }
        if !c.foreign
            && let Some(instead) = obsolete(tag)
        {
            out.push(Raw::new(
                at,
                Level::Warning,
                "deprecated-element",
                format!("<{tag}> is obsolete{instead}"),
            ));
        }
        if tag == "button"
            && (c.form || node.has_attr("form"))
            && let Some(message) = submits_by_default(*node)
        {
            out.push(Raw::new(at, Level::Note, "button-type", message));
        }
        if let Some(message) = unsafe_target(*node, tag, base_blank) {
            out.push(Raw::new(at, Level::Note, "target-blank", message));
        }
        // Tables: their rows, the cells in each row, and header cells.
        match tag {
            "table" if !c.foreign => {
                tables.insert(
                    i,
                    Table {
                        node: *node,
                        hidden: c.hidden,
                        rows: 0,
                        columns: 0,
                        headers: false,
                    },
                );
            }
            "tr" => {
                if let Some(table) = c.table.and_then(|t| tables.get_mut(&t.id().index())) {
                    table.rows += 1;
                }
            }
            "td" | "th" => {
                let table = c.table.and_then(|t| tables.get_mut(&t.id().index()));
                if let (Some(table), Some(row)) = (table, c.row) {
                    let cells = row_cells.entry(row.id().index()).or_default();
                    *cells += 1;
                    table.columns = table.columns.max(*cells);
                    table.headers |= tag == "th" || has_role(*node, &["columnheader", "rowheader"]);
                }
            }
            _ => {}
        }
    }

    for table in tables.values() {
        let layout = has_role(table.node, &["presentation", "none"]);
        if !table.hidden && !layout && !table.headers && table.rows >= 2 && table.columns >= 2 {
            out.push(Raw::new(
                start(table.node),
                Level::Warning,
                "table-header",
                format!(
                    "<table> of {} rows and {} columns has no header cells (<th>); \
                     a layout table takes role=presentation",
                    table.rows, table.columns
                ),
            ));
        }
    }
    document.check(out);
}

/// Where an element is, worked out top-down in one pass.
#[derive(Clone, Copy)]
struct Context<'a> {
    /// The `<template>` whose content it is (by index; that content is a
    /// separate fragment, with its own ids and heading sequence), or
    /// [`DOCUMENT`].
    scope: usize,
    /// In (or itself) a `hidden`, `aria-hidden=true`, `display: none` or
    /// `visibility: hidden` element: see [`hides_subtree`].
    hidden: bool,
    /// In `<svg>` or `<math>` (outside a `<foreignObject>`), where HTML's
    /// element rules do not apply.
    foreign: bool,
    /// In a `<form>`.
    form: bool,
    /// The nearest `<a href>` or `<button>` around it.
    interactive: Option<NodeRef<'a>>,
    /// The nearest `<label>` around it.
    label: Option<NodeRef<'a>>,
    /// The nearest `<table>` and `<tr>` around it.
    table: Option<NodeRef<'a>>,
    row: Option<NodeRef<'a>>,
}

/// The scope of everything outside `<template>` content.
const DOCUMENT: usize = usize::MAX;

impl<'a> Context<'a> {
    fn top() -> Context<'a> {
        Context {
            scope: DOCUMENT,
            hidden: false,
            foreign: false,
            form: false,
            interactive: None,
            label: None,
            table: None,
            row: None,
        }
    }

    /// The context of `parent`'s children, when this is `parent`'s.
    fn inside(self, parent: NodeRef<'a>) -> Context<'a> {
        let mut c = self;
        match parent.tag_name() {
            // A separate fragment: no form, label, link or table around it.
            Some("template") => {
                c = Context {
                    scope: parent.id().index(),
                    hidden: self.hidden,
                    ..Context::top()
                };
            }
            Some("svg" | "math") => c.foreign = true,
            Some("foreignobject") => c.foreign = false,
            Some("form") => c.form = true,
            Some("label") => c.label = Some(parent),
            Some("button") => c.interactive = Some(parent),
            Some("a") if parent.has_attr("href") => c.interactive = Some(parent),
            Some("table") => {
                c.table = Some(parent);
                c.row = None;
            }
            Some("tr") => c.row = Some(parent),
            _ => {}
        }
        c
    }
}

/// A `<table>` and what its rows hold.
struct Table<'a> {
    node: NodeRef<'a>,
    hidden: bool,
    rows: usize,
    /// The most cells in one row.
    columns: usize,
    /// Whether a cell is a `<th>` (or has a header role).
    headers: bool,
}

/// The first doctype, `<html>`, `<head>` and `<title>` of the document
/// (outside `<template>` content and SVG).
#[derive(Default)]
struct DocumentParts<'a> {
    doctype: Option<NodeRef<'a>>,
    html: Option<NodeRef<'a>>,
    head: Option<NodeRef<'a>>,
    title: Option<NodeRef<'a>>,
}

impl DocumentParts<'_> {
    /// `html-lang` for a document without an `<html>` tag, and
    /// `missing-title`. A fragment (no doctype, `<html>` or `<head>`) has
    /// neither to check.
    fn check(&self, out: &mut Vec<Raw>) {
        let Some(document) = self.head.or(self.html).or(self.doctype) else {
            return;
        };
        if let (None, Some(doctype)) = (self.html, self.doctype) {
            out.push(Raw::new(
                start(doctype),
                Level::Error,
                "html-lang",
                "document has no <html> start tag, so no lang attribute".to_string(),
            ));
        }
        match self.title {
            None => out.push(Raw::new(
                start(document),
                Level::Error,
                "missing-title",
                "document has no <title>".to_string(),
            )),
            Some(title) if title.text_content().trim().is_empty() => out.push(Raw::new(
                start(title),
                Level::Error,
                "missing-title",
                "<title> is empty".to_string(),
            )),
            Some(_) => {}
        }
    }
}

/// `html-lang`: what is wrong with the `lang` of an `<html>` element.
fn missing_lang(html: NodeRef<'_>) -> Option<String> {
    let Some(lang) = html.attr("lang").or_else(|| html.attr("xml:lang")) else {
        return Some("<html> has no lang attribute".to_string());
    };
    let lang = lang.trim();
    if lang.is_empty() {
        Some("<html> has an empty lang attribute".to_string())
    } else if !is_language_tag(lang) {
        Some(format!(
            "lang={:?} is not a language tag (like en or en-US)",
            capped(lang)
        ))
    } else {
        None
    }
}

/// Whether `tag` is a well-formed BCP 47 language tag: a 2–3 or 5–8 letter
/// language (or `i` / `x` for the grandfathered and private-use forms), then
/// subtags of 1 to 8 letters and digits, all separated by `-`. The registry
/// itself is not checked.
fn is_language_tag(tag: &str) -> bool {
    let mut subtags = tag.split('-');
    let language = subtags.next().unwrap_or("");
    let letters = language.chars().all(|c| c.is_ascii_alphabetic());
    let length_ok = matches!(language.len(), 2..=3 | 5..=8)
        || language.eq_ignore_ascii_case("i")
        || language.eq_ignore_ascii_case("x");
    letters
        && length_ok
        && subtags
            .all(|s| (1..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// `s`, cut to its first 40 characters (with `…`) for a message.
pub(crate) fn capped(s: &str) -> String {
    const LONG: usize = 40;
    match s.char_indices().nth(LONG) {
        Some((at, _)) => format!("{}…", s.get(..at).unwrap_or(s)),
        None => s.to_string(),
    }
}

/// `form-label`: the finding for a form control that nothing labels.
///
/// A control is labelled by a `<label for>` with its id, a `<label>` around
/// it, `aria-label`, an `aria-labelledby` that resolves, `title`, or (as
/// axe-core accepts) a `placeholder`; a `<label>` counts when it has text
/// or another name. Hidden inputs and buttons (their value or type names
/// them, or `empty-button` / `img-alt` checks them) need none.
fn missing_label(
    node: NodeRef<'_>,
    tag: &str,
    c: Context<'_>,
    named: &[bool],
    labelled: &HashSet<&str>,
    targets: &Targets<'_>,
) -> Option<String> {
    let what = match tag {
        "select" | "textarea" => format!("<{tag}>"),
        "input" => {
            let kind = input_type(node);
            if matches!(
                kind.as_str(),
                "hidden" | "submit" | "reset" | "button" | "image"
            ) {
                return None;
            }
            match node.attr("type") {
                Some(_) => format!("<input type={kind}>"),
                None => "<input>".to_string(),
            }
        }
        _ => return None,
    };
    let is_named = |n: NodeRef<'_>| named.get(n.id().index()) == Some(&true);
    let labelled = has_label(node, targets)
        || non_blank(node.attr("placeholder"))
        || node.attr("id").is_some_and(|id| labelled.contains(id))
        || c.label.is_some_and(is_named);
    (!labelled).then(|| format!("{what} has no label"))
}

/// `img-dimensions`: an image without a `width` and a `height` (attributes,
/// or the inline style's `width` / `height`, or an `aspect-ratio`) takes no
/// room until it loads, and then pushes the page down.
fn missing_dimensions(img: NodeRef<'_>) -> Option<String> {
    let styled = |name: &str| style_declarations(img).any(|(n, _)| n.eq_ignore_ascii_case(name));
    if styled("aspect-ratio") {
        return None;
    }
    let width = img.has_attr("width") || styled("width");
    let height = img.has_attr("height") || styled("height");
    let missing = match (width, height) {
        (true, true) => return None,
        (false, false) => "width and height",
        (false, true) => "width",
        (true, false) => "height",
    };
    Some(format!(
        "<img> has no {missing}, so the page shifts when it loads"
    ))
}

/// The `name: value` declarations of an element's inline `style`, trimmed.
fn style_declarations<'a>(node: NodeRef<'a>) -> impl Iterator<Item = (&'a str, &'a str)> {
    node.attr("style")
        .into_iter()
        .flat_map(|style| style.split(';'))
        .filter_map(|declaration| {
            let (name, value) = declaration.split_once(':')?;
            Some((name.trim(), value.trim()))
        })
}

/// The first word of a CSS value, before any `!important`.
fn css_keyword(value: &str) -> &str {
    value
        .split(|c: char| c.is_ascii_whitespace() || c == '!')
        .find(|v| !v.is_empty())
        .unwrap_or("")
}

/// Whether `node` has one of `roles` (ASCII case-insensitive) in its
/// `role` list.
fn has_role(node: NodeRef<'_>, roles: &[&str]) -> bool {
    node.attr("role").is_some_and(|list| {
        list.split_ascii_whitespace()
            .any(|r| roles.iter().any(|role| r.eq_ignore_ascii_case(role)))
    })
}

/// Interactive content, which HTML does not allow inside a link or a button:
/// links, buttons, form controls, embedded content you can operate, and any
/// element in the tab order through `tabindex`.
fn is_interactive(node: NodeRef<'_>, tag: &str) -> bool {
    let interactive = match tag {
        "a" => node.has_attr("href"),
        "button" | "details" | "embed" | "iframe" | "label" | "select" | "textarea" => true,
        "input" => input_type(node) != "hidden",
        "audio" | "video" => node.has_attr("controls"),
        "img" => node.has_attr("usemap"),
        _ => false,
    };
    interactive
        || node
            .attr("tabindex")
            .and_then(parse_integer)
            .is_some_and(|n| n >= 0)
}

/// An integer by HTML's rules: leading whitespace, an optional sign, then
/// digits, ignoring what follows them (saturating, not overflowing).
fn parse_integer(s: &str) -> Option<i64> {
    let s = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (negative, rest) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let len = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let digits = rest.get(..len).filter(|d| !d.is_empty())?;
    let n = digits.bytes().fold(0i64, |n, d| {
        n.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    });
    Some(if negative { -n } else { n })
}

/// `deprecated-element`: for an obsolete element, what to use instead (as
/// `": use …"`, or empty when nothing replaces it).
fn obsolete(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "acronym" => ": use <abbr>",
        "applet" => ": use <object> or <embed>",
        "basefont" | "big" | "blink" | "center" | "font" | "marquee" | "multicol" | "nobr"
        | "spacer" => ": use CSS",
        "bgsound" => ": use <audio>",
        "dir" => ": use <ul>",
        "frame" | "frameset" | "noframes" => ": use <iframe> or CSS",
        "isindex" => ": use a <form> with an <input>",
        "listing" | "plaintext" | "xmp" => ": use <pre> and <code>",
        "strike" => ": use <s> or <del>",
        "tt" => ": use <code>, <kbd>, <samp> or CSS",
        "keygen" | "menuitem" | "nextid" | "noembed" => "",
        _ => return None,
    })
}

/// `button-type`: a `<button>` in a form submits it unless its `type` says
/// otherwise, which is easy to miss.
fn submits_by_default(button: NodeRef<'_>) -> Option<String> {
    match button.attr("type").map(str::trim) {
        None => Some(
            "<button> in a form has no type, so it submits the form \
             (add type=submit or type=button)"
                .to_string(),
        ),
        Some(t)
            if !["submit", "reset", "button"]
                .iter()
                .any(|k| t.eq_ignore_ascii_case(k)) =>
        {
            Some(format!(
                "<button type={:?}> is no button type, so it submits the form",
                capped(t)
            ))
        }
        Some(_) => None,
    }
}

/// Whether a `target` names a new browsing context (`_blank`, any case).
fn is_blank_target(target: &str) -> bool {
    target.trim().eq_ignore_ascii_case("_blank")
}

/// `target-blank`: a link that opens an http(s) URL in a new tab, letting
/// that page reach back through `window.opener` — which every current
/// browser prevents unless `rel=opener` asks for it, but older ones allow
/// without `rel=noopener` (or `noreferrer`). Relative links stay on the
/// same site, where it does not matter.
fn unsafe_target(node: NodeRef<'_>, tag: &str, base_blank: bool) -> Option<String> {
    if !matches!(tag, "a" | "area") {
        return None;
    }
    let href = node.attr("href")?.trim();
    let blank = match node.attr("target") {
        Some(target) => is_blank_target(target),
        None => base_blank,
    };
    let external = ["http:", "https:", "//"].iter().any(|scheme| {
        href.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    if !blank || !external {
        return None;
    }
    let rel = |kind: &str| has_token(node.attr("rel"), kind);
    if rel("opener") {
        Some("rel=opener lets the page that target=_blank opens navigate this one".to_string())
    } else if !rel("noopener") && !rel("noreferrer") {
        Some(
            "target=_blank without rel=noopener: in older browsers the page it opens \
             can navigate this one"
                .to_string(),
        )
    } else {
        None
    }
}

/// Whether the space-separated `list` has `token` (ASCII case-insensitive).
fn has_token(list: Option<&str>, token: &str) -> bool {
    list.is_some_and(|list| {
        list.split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case(token))
    })
}

/// `invalid-role` and `invalid-aria-attr`.
fn check_aria(node: NodeRef<'_>, at: usize, out: &mut Vec<Raw>) {
    if let Some(list) = node.attr("role") {
        let roles: Vec<&str> = list.split_ascii_whitespace().collect();
        let valid = |r: &&str| {
            let r = r.to_ascii_lowercase();
            ARIA_ROLES.contains(&r.as_str())
        };
        // Browsers take the first role they know (later ones are
        // fallbacks), so one valid role is enough.
        if !roles.is_empty() && !roles.iter().any(valid) {
            let message = match roles.as_slice() {
                [role] if ABSTRACT_ROLES.contains(&role.to_ascii_lowercase().as_str()) => {
                    format!("role {role:?} is an abstract ARIA role, not for use in content")
                }
                [role] => format!(
                    "role {:?} is not an ARIA role{}",
                    capped(role),
                    suggestion(role, ARIA_ROLES, true)
                ),
                roles => format!("role list {} has no ARIA role", quoted(roles)),
            };
            out.push(Raw::new(at, Level::Error, "invalid-role", message));
        }
    }
    for (name, _) in node.attributes() {
        let known = |name: &str| {
            ARIA_ATTRIBUTES
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name))
        };
        if name
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("aria-"))
            && !known(name)
        {
            out.push(Raw::new(
                at,
                Level::Error,
                "invalid-aria-attr",
                format!(
                    "{} is not an ARIA attribute{}",
                    capped(name),
                    suggestion(name, ARIA_ATTRIBUTES, false)
                ),
            ));
        }
    }
}

/// ` (did you mean X?)` for a misspelling of one of `known`, or nothing.
fn suggestion(word: &str, known: &[&str], quote: bool) -> String {
    // Long words are no typos, and would make the edit distance slow.
    if word.len() > 40 {
        return String::new();
    }
    let word = word.to_ascii_lowercase();
    match crate::args::closest(&word, known.iter().copied()) {
        Some(close) if quote => format!(" (did you mean {close:?}?)"),
        Some(close) => format!(" (did you mean {close}?)"),
        None => String::new(),
    }
}

/// `ids` quoted for a message, at most a few (an attribute can list
/// thousands).
fn quoted(ids: &[&str]) -> String {
    const SHOWN: usize = 3;
    let shown: Vec<String> = ids
        .iter()
        .take(SHOWN)
        .map(|id| format!("{:?}", capped(id)))
        .collect();
    let mut s = shown.join(", ");
    if ids.len() > SHOWN {
        s.push_str(&format!(" and {} more", ids.len() - SHOWN));
    }
    s
}

/// The roles of WAI-ARIA 1.2 and the 1.3 draft, Digital Publishing ARIA and
/// Graphics ARIA that content may use.
const ARIA_ROLES: &[&str] = &[
    "alert",
    "alertdialog",
    "application",
    "article",
    "banner",
    "blockquote",
    "button",
    "caption",
    "cell",
    "checkbox",
    "code",
    "columnheader",
    "combobox",
    "comment",
    "complementary",
    "contentinfo",
    "definition",
    "deletion",
    "dialog",
    "directory",
    "document",
    "emphasis",
    "feed",
    "figure",
    "form",
    "generic",
    "grid",
    "gridcell",
    "group",
    "heading",
    "image",
    "img",
    "insertion",
    "link",
    "list",
    "listbox",
    "listitem",
    "log",
    "main",
    "mark",
    "marquee",
    "math",
    "menu",
    "menubar",
    "menuitem",
    "menuitemcheckbox",
    "menuitemradio",
    "meter",
    "navigation",
    "none",
    "note",
    "option",
    "paragraph",
    "presentation",
    "progressbar",
    "radio",
    "radiogroup",
    "region",
    "row",
    "rowgroup",
    "rowheader",
    "scrollbar",
    "search",
    "searchbox",
    "sectionfooter",
    "sectionheader",
    "separator",
    "slider",
    "spinbutton",
    "status",
    "strong",
    "subscript",
    "suggestion",
    "superscript",
    "switch",
    "tab",
    "table",
    "tablist",
    "tabpanel",
    "term",
    "textbox",
    "time",
    "timer",
    "toolbar",
    "tooltip",
    "tree",
    "treegrid",
    "treeitem",
    "doc-abstract",
    "doc-acknowledgments",
    "doc-afterword",
    "doc-appendix",
    "doc-backlink",
    "doc-biblioentry",
    "doc-bibliography",
    "doc-biblioref",
    "doc-chapter",
    "doc-colophon",
    "doc-conclusion",
    "doc-cover",
    "doc-credit",
    "doc-credits",
    "doc-dedication",
    "doc-endnote",
    "doc-endnotes",
    "doc-epigraph",
    "doc-epilogue",
    "doc-errata",
    "doc-example",
    "doc-footnote",
    "doc-foreword",
    "doc-glossary",
    "doc-glossref",
    "doc-index",
    "doc-introduction",
    "doc-noteref",
    "doc-notice",
    "doc-pagebreak",
    "doc-pagefooter",
    "doc-pageheader",
    "doc-pagelist",
    "doc-part",
    "doc-preface",
    "doc-prologue",
    "doc-pullquote",
    "doc-qna",
    "doc-subtitle",
    "doc-tip",
    "doc-toc",
    "graphics-document",
    "graphics-object",
    "graphics-symbol",
];

/// ARIA's abstract roles, which only structure the taxonomy.
const ABSTRACT_ROLES: &[&str] = &[
    "command",
    "composite",
    "input",
    "landmark",
    "range",
    "roletype",
    "section",
    "sectionhead",
    "select",
    "structure",
    "widget",
    "window",
];

/// The `aria-*` attributes of WAI-ARIA 1.2 and the 1.3 draft.
const ARIA_ATTRIBUTES: &[&str] = &[
    "aria-actions",
    "aria-activedescendant",
    "aria-atomic",
    "aria-autocomplete",
    "aria-braillelabel",
    "aria-brailleroledescription",
    "aria-busy",
    "aria-checked",
    "aria-colcount",
    "aria-colindex",
    "aria-colindextext",
    "aria-colspan",
    "aria-controls",
    "aria-current",
    "aria-describedby",
    "aria-description",
    "aria-details",
    "aria-disabled",
    "aria-dropeffect",
    "aria-errormessage",
    "aria-expanded",
    "aria-flowto",
    "aria-grabbed",
    "aria-haspopup",
    "aria-hidden",
    "aria-invalid",
    "aria-keyshortcuts",
    "aria-label",
    "aria-labelledby",
    "aria-level",
    "aria-live",
    "aria-modal",
    "aria-multiline",
    "aria-multiselectable",
    "aria-orientation",
    "aria-owns",
    "aria-placeholder",
    "aria-posinset",
    "aria-pressed",
    "aria-readonly",
    "aria-relevant",
    "aria-required",
    "aria-roledescription",
    "aria-rowcount",
    "aria-rowindex",
    "aria-rowindextext",
    "aria-rowspan",
    "aria-selected",
    "aria-setsize",
    "aria-sort",
    "aria-valuemax",
    "aria-valuemin",
    "aria-valuenow",
    "aria-valuetext",
];

/// What in-page references can point at: every id and every `<a name>` in
/// the file. `<template>` content counts too: scripts stamp it into the
/// page, so references into and out of it may well resolve there.
struct Targets<'a> {
    ids: HashSet<&'a str>,
    names: HashSet<&'a str>,
}

impl<'a> Targets<'a> {
    fn new(order: &[NodeRef<'a>]) -> Targets<'a> {
        let (mut ids, mut names) = (HashSet::new(), HashSet::new());
        for node in order {
            if let Some(id) = node.attr("id").filter(|id| !id.is_empty()) {
                ids.insert(id);
            }
            if node.tag_name() == Some("a")
                && let Some(name) = node.attr("name").filter(|name| !name.is_empty())
            {
                names.insert(name);
            }
        }
        Targets { ids, names }
    }

    /// The ids in the space-separated `list` that no element has.
    fn missing<'l>(&self, list: &'l str) -> Vec<&'l str> {
        let mut seen = HashSet::new();
        list.split_ascii_whitespace()
            .filter(|id| !self.ids.contains(id) && seen.insert(*id))
            .collect()
    }

    /// Whether the space-separated `list` names at least one existing id.
    fn any(&self, list: Option<&str>) -> bool {
        list.is_some_and(|list| {
            list.split_ascii_whitespace()
                .any(|id| self.ids.contains(id))
        })
    }

    /// Whether an in-page link to `#fragment` has a target: an id, or an
    /// `<a name>`, equal to the fragment as written or percent-decoded.
    fn has_fragment(&self, fragment: &str) -> bool {
        let found = |f: &str| self.ids.contains(f) || self.names.contains(f);
        found(fragment) || percent_decode(fragment).is_some_and(|f| found(&f))
    }
}

/// `missing-id-ref` and `missing-anchor`: ARIA and `<label for>` references
/// to ids no element has, and in-page links to targets that do not exist.
fn check_references(
    node: NodeRef<'_>,
    tag: &str,
    targets: &Targets<'_>,
    has_base: bool,
    at: usize,
    out: &mut Vec<Raw>,
) {
    for attr in ["aria-labelledby", "aria-describedby"] {
        let missing = node.attr(attr).map(|list| targets.missing(list));
        let message = match missing.as_deref() {
            None | Some([]) => continue,
            Some([id]) => format!("{attr} refers to id {id:?}, which does not exist"),
            Some(ids) => format!("{attr} refers to ids {}, which do not exist", quoted(ids)),
        };
        out.push(Raw::new(at, Level::Error, "missing-id-ref", message));
    }
    if tag == "label"
        && let Some(id) = node.attr("for").filter(|id| !id.trim().is_empty())
        && !targets.ids.contains(id)
    {
        out.push(Raw::new(
            at,
            Level::Error,
            "missing-id-ref",
            format!("<label for> refers to id {id:?}, which does not exist"),
        ));
    }
    // With a `<base href>`, `#x` points at the base URL's page, not this one.
    if matches!(tag, "a" | "area")
        && !has_base
        && let Some(fragment) = node.attr("href").and_then(|h| h.trim().strip_prefix('#'))
        && is_anchor(fragment)
        && !targets.has_fragment(fragment)
    {
        let anchor = format!("#{fragment}");
        out.push(Raw::new(
            at,
            Level::Warning,
            "missing-anchor",
            format!("in-page link to {anchor:?} has no target (no such id or <a name>)"),
        ));
    }
}

/// Whether a link's `#fragment` names an element of the page: not `#` or
/// `#top` (the top of the page), a `#/route` or `#!/route` (client-side
/// routing), or a `#:~:text=` directive.
pub(crate) fn is_anchor(fragment: &str) -> bool {
    !(fragment.is_empty()
        || fragment.eq_ignore_ascii_case("top")
        || fragment.starts_with(['/', '!'])
        || fragment.starts_with(":~:"))
}

/// `s` with its `%XX` escapes decoded, when it has any and the result is
/// UTF-8.
pub(crate) fn percent_decode(s: &str) -> Option<String> {
    if !s.contains('%') {
        return None;
    }
    let hex = |b: u8| {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let mut bytes = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let escape = match tail {
            [hi, lo, more @ ..] if b == b'%' => {
                hex(*hi).zip(hex(*lo)).map(|(h, l)| (h * 16 + l, more))
            }
            _ => None,
        };
        match escape {
            Some((byte, more)) => {
                bytes.push(byte);
                rest = more;
            }
            None => {
                bytes.push(b);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).ok()
}

/// The `img-alt`, `empty-link` or `empty-button` finding for an element
/// that needs a name (or an image alternative) and has none.
fn missing_name(
    node: NodeRef<'_>,
    tag: &str,
    has_name: bool,
    targets: &Targets<'_>,
) -> Option<(&'static str, String)> {
    match tag {
        "img" if !img_has_alternative(node, targets) => Some((
            "img-alt",
            "<img> has no alt attribute (use alt=\"\" for a decorative image)".to_string(),
        )),
        "input" if input_type(node) == "image" && !has_name => Some((
            "img-alt",
            "<input type=image> has no alt text or accessible name".to_string(),
        )),
        "a" | "area" if node.has_attr("href") && !has_name => Some((
            "empty-link",
            format!("<{tag}> link has no text or accessible name"),
        )),
        "button" if !has_name => Some((
            "empty-button",
            "<button> has no text or accessible name".to_string(),
        )),
        "input" if input_type(node) == "button" && !has_name => Some((
            "empty-button",
            "<input type=button> has no value or accessible name".to_string(),
        )),
        _ => None,
    }
}

fn non_blank(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty())
}

/// Whether `node` itself supplies an accessible name or visible text.
fn names_itself(node: NodeRef<'_>, targets: &Targets<'_>) -> bool {
    if let Some(text) = node.text() {
        return !text.trim().is_empty();
    }
    let Some(tag) = node.tag_name() else {
        return false;
    };
    has_label(node, targets)
        || match tag {
            "img" | "area" => non_blank(node.attr("alt")),
            "input" => match input_type(node).as_str() {
                "image" => non_blank(node.attr("alt")),
                "submit" | "reset" => true,
                _ => non_blank(node.attr("value")),
            },
            _ => false,
        }
}

/// Elements whose content is never shown (or hidden from assistive tech).
fn is_hidden(node: NodeRef<'_>) -> bool {
    matches!(
        node.tag_name(),
        Some("script" | "style" | "template" | "head")
    ) || hides_subtree(node)
}

/// Elements that hide themselves and all their content: `hidden`,
/// `aria-hidden=true` (hidden from assistive technology), or an inline
/// `style` with `display: none` or `visibility: hidden` (as `domq`'s text
/// output reads it; no style sheets).
fn hides_subtree(node: NodeRef<'_>) -> bool {
    node.has_attr("hidden")
        || node
            .attr("aria-hidden")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        || style_declarations(node).any(|(name, value)| {
            let value = css_keyword(value);
            (name.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none"))
                || (name.eq_ignore_ascii_case("visibility") && value.eq_ignore_ascii_case("hidden"))
        })
}

/// Whether an element is named by an attribute: `aria-label`, `title`, or
/// an `aria-labelledby` that refers to at least one existing id.
fn has_label(node: NodeRef<'_>, targets: &Targets<'_>) -> bool {
    non_blank(node.attr("aria-label"))
        || non_blank(node.attr("title"))
        || targets.any(node.attr("aria-labelledby"))
}

fn img_has_alternative(img: NodeRef<'_>, targets: &Targets<'_>) -> bool {
    img.has_attr("alt")
        || has_label(img, targets)
        || img.attr("role").is_some_and(|r| {
            r.split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("presentation") || r.eq_ignore_ascii_case("none"))
        })
}

fn input_type(input: NodeRef<'_>) -> String {
    input
        .attr("type")
        .unwrap_or("text")
        .trim()
        .to_ascii_lowercase()
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag.as_bytes() {
        [b'h', d @ b'1'..=b'6'] => Some(d - b'0'),
        _ => None,
    }
}

// --- parse errors -----------------------------------------------------------

fn check_parse_errors(src: &str, dom: &Dom, order: &[NodeRef<'_>], out: &mut Vec<Raw>) {
    // Elements closed by recovery end exactly where the error is (the start
    // of the closing tag, or the end of the input) and lack their own end
    // tag. Find them for every such error position, in one pass.
    let closing: HashSet<usize> = dom
        .errors()
        .iter()
        .filter(|e| {
            matches!(
                e.kind,
                ErrorKind::ImplicitlyClosed | ErrorKind::MismatchedEndTag
            )
        })
        .map(|e| e.position)
        .collect();
    let mut closed: HashMap<usize, Vec<NodeRef<'_>>> = HashMap::new();
    for node in order {
        let (Some(tag), Some(range)) = (node.tag_name(), node.source_range()) else {
            continue;
        };
        let end = range.end;
        if closing.contains(&end) && can_be_open(src, *node, range, tag) {
            closed.entry(end).or_default().push(*node);
        }
    }
    // The elements ending at one position are nested, so only the innermost
    // (last in document order) can end with an end tag of its own: in
    // `<div><div>x</div>` at the end of input, the `</div>` is the inner one's.
    let opens = end_tag_opens(src);
    for elements in closed.values_mut() {
        let innermost = elements
            .last()
            .and_then(|n| Some((n.tag_name()?, n.source_range()?)));
        if innermost.is_some_and(|(tag, range)| ends_with_end_tag(src, &opens, range, tag)) {
            elements.pop();
        }
    }

    let mut done: HashSet<usize> = HashSet::new();
    for e in dom.errors() {
        match e.kind {
            ErrorKind::ImplicitlyClosed | ErrorKind::MismatchedEndTag => {
                // The builder records one error per element it closes.
                if done.insert(e.position) {
                    let elements = closed.get(&e.position).map_or(&[][..], Vec::as_slice);
                    recovered_close(src, e, elements, out);
                }
            }
            _ => out.push(other_parse_error(src, e)),
        }
    }
}

/// Findings for elements closed by recovery at `e` (outermost first).
fn recovered_close(src: &str, e: &ParseError, elements: &[NodeRef<'_>], out: &mut Vec<Raw>) {
    let at = e.position;
    let by = match tag_at(src, at) {
        Some(tag) => tag,
        None if at >= src.len() => "the end of input".to_string(),
        None => "text".to_string(),
    };
    let required: Vec<NodeRef<'_>> = elements
        .iter()
        .copied()
        .filter(|n| !n.tag_name().is_some_and(optional_end_tag))
        .collect();
    // Innermost first, at most a few (a stray `</body>` can close thousands).
    let tags = |nodes: &[NodeRef<'_>], end: &str| -> String {
        const SHOWN: usize = 3;
        let mut s: String = nodes
            .iter()
            .rev()
            .take(SHOWN)
            .filter_map(|n| n.tag_name())
            .map(|t| format!("<{end}{t}>"))
            .collect();
        if nodes.len() > SHOWN {
            s.push_str(&format!(" and {} more", nodes.len() - SHOWN));
        }
        s
    };
    let Some(&innermost) = required.last() else {
        // Only optional end tags were left out: valid HTML.
        let level = match (elements.is_empty(), &e.kind) {
            // Nothing to show for it: keep the parser's verdict.
            (true, ErrorKind::MismatchedEndTag) => Level::Warning,
            _ => Level::Note,
        };
        let what = match elements {
            [] => "element".to_string(),
            _ => tags(elements, ""),
        };
        let rule = if level == Level::Note {
            "implicitly-closed"
        } else {
            "mismatched-end-tag"
        };
        out.push(Raw::new(
            at,
            level,
            rule,
            format!("{what} implicitly closed by {by}"),
        ));
        return;
    };
    let opened = |n: NodeRef<'_>| format!("<{}> opened at", n.tag_name().unwrap_or("element"));
    match e.kind {
        ErrorKind::MismatchedEndTag => out.push(
            Raw::new(
                at,
                Level::Warning,
                "mismatched-end-tag",
                format!("missing {} before {by}", tags(&required, "/")),
            )
            .related(start(innermost), opened(innermost)),
        ),
        _ if at >= src.len() => {
            for n in required {
                let tag = n.tag_name().unwrap_or("element");
                out.push(Raw::new(
                    start(n),
                    Level::Warning,
                    "unclosed-element",
                    format!("<{tag}> is never closed"),
                ));
            }
        }
        _ => out.push(
            Raw::new(
                at,
                Level::Warning,
                "unclosed-element",
                format!("missing {} before {by}", tags(&required, "/")),
            )
            .related(start(innermost), opened(innermost)),
        ),
    }
}

/// Elements whose end tag HTML lets you omit.
fn optional_end_tag(tag: &str) -> bool {
    matches!(
        tag,
        "html"
            | "head"
            | "body"
            | "li"
            | "dt"
            | "dd"
            | "p"
            | "rb"
            | "rt"
            | "rtc"
            | "rp"
            | "optgroup"
            | "option"
            | "colgroup"
            | "caption"
            | "thead"
            | "tbody"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
    )
}

/// Whether an element can have been left open (it still needs an end tag of
/// its own to be closed): not void, and not self-closing (`<path/>`: no
/// children, and its source ends in `/>`).
fn can_be_open(src: &str, node: NodeRef<'_>, range: Range<usize>, tag: &str) -> bool {
    let self_closing =
        || node.first_child().is_none() && src.get(range).is_some_and(|s| s.ends_with("/>"));
    !is_void(tag) && !self_closing()
}

/// Elements that never have content or an end tag.
fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// The byte offset of every `</` in `src`, in order.
fn end_tag_opens(src: &str) -> Vec<usize> {
    src.as_bytes()
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair == b"</")
        .map(|(i, _)| i)
        .collect()
}

/// Whether the source of an element (`range`) ends with its own end tag:
/// its last `</` (from `opens`, see [`end_tag_opens`]) is followed by `tag`
/// (ASCII case-insensitive), then by anything up to a `>` that ends the
/// range — whitespace, attributes, a `/` — or by the end of the input. So
/// `</p>`, `</P\n\n  >`, `</p class=x>`, `</p/>` and `</p` at the very end
/// all count. A binary search, so O(log n) per element.
fn ends_with_end_tag(src: &str, opens: &[usize], range: Range<usize>, tag: &str) -> bool {
    let last = opens.partition_point(|&at| at + 2 <= range.end);
    let Some(&at) = last.checked_sub(1).and_then(|i| opens.get(i)) else {
        return false;
    };
    let Some(tail) = src.get(at + 2..range.end).filter(|_| at >= range.start) else {
        return false;
    };
    let name_len = tail
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(tail.len());
    let (Some(name), Some(rest)) = (tail.get(..name_len), tail.get(name_len..)) else {
        return false;
    };
    name.eq_ignore_ascii_case(tag)
        && match tag_end(rest) {
            Some(gt) => gt + 1 == rest.len(),
            None => range.end >= src.len(),
        }
}

/// The offset of the `>` that ends a tag, in `rest` (what follows the tag
/// name), skipping quoted attribute values; `None` if the tag never ends.
fn tag_end(rest: &str) -> Option<usize> {
    let (mut quote, mut after_eq) = (None, false);
    for (i, c) in rest.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '>' => return Some(i),
                '"' | '\'' if after_eq => quote = Some(c),
                '=' => after_eq = true,
                c if c.is_ascii_whitespace() => {}
                _ => after_eq = false,
            },
        }
    }
    None
}

/// Any other recovered parse error.
fn other_parse_error(src: &str, e: &ParseError) -> Raw {
    let (level, rule) = match e.kind {
        ErrorKind::UnknownEntity => (Level::Note, "unknown-entity"),
        ErrorKind::MissingSemicolon => (Level::Note, "missing-semicolon"),
        ErrorKind::StrayEndTag => (Level::Warning, "stray-end-tag"),
        ErrorKind::UnterminatedTag => (Level::Warning, "unterminated-tag"),
        ErrorKind::UnterminatedComment => (Level::Warning, "unterminated-comment"),
        ErrorKind::UnterminatedCdata => (Level::Warning, "unterminated-cdata"),
        ErrorKind::UnexpectedEof => (Level::Warning, "unexpected-eof"),
        ErrorKind::BogusComment => (Level::Warning, "bogus-comment"),
        ErrorKind::UnexpectedEqualsSign => (Level::Warning, "unexpected-equals-sign"),
        _ => (Level::Warning, "parse-error"),
    };
    let message = match (&e.kind, tag_at(src, e.position)) {
        (ErrorKind::StrayEndTag, Some(tag)) => format!("{}: {tag}", e.message()),
        _ => e.message().to_string(),
    };
    Raw::new(e.position, level, rule, message)
}

/// The tag (`<li>`, `</div>`) that starts at byte `at` of `src`, if any.
fn tag_at(src: &str, at: usize) -> Option<String> {
    let rest = src.get(at..)?.strip_prefix('<')?;
    let (slash, rest) = match rest.strip_prefix('/') {
        Some(rest) => ("/", rest),
        None => ("", rest),
    };
    let len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(rest.len());
    let name = rest
        .get(..len)
        .filter(|n| n.starts_with(|c: char| c.is_ascii_alphabetic()))?;
    Some(format!("<{slash}{}>", name.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The findings in `html` but `img-dimensions`, a note on nearly every
    /// `<img>` here (`image_dimensions` tests it).
    fn findings(html: &str) -> impl Iterator<Item = Finding> {
        check(html)
            .into_iter()
            .filter(|f| f.rule != "img-dimensions")
    }

    fn rules(html: &str) -> Vec<(usize, usize, &'static str)> {
        findings(html).map(|f| (f.line, f.column, f.rule)).collect()
    }

    fn report(html: &str) -> Vec<(usize, usize, Level, &'static str, String)> {
        findings(html)
            .map(|f| (f.line, f.column, f.level, f.rule, f.message))
            .collect()
    }

    #[test]
    fn positions_count_lines_and_chars_like_line_col() {
        // `\r\n` and a lone `\r` each end a line; columns count characters.
        let src = "<p id=a>é😀</p>\r\n<b>x\r<i>é</i> <img src=a></b><p id=a></p>";
        let findings = check(src);
        assert_eq!(domq::line_col(src, src.find("<img").unwrap_or(0)), (3, 10));
        assert_eq!(domq::line_col(src, src.rfind("<p").unwrap_or(0)), (3, 25));
        let found: Vec<_> = findings
            .iter()
            .map(|f| (f.line, f.column, f.rule, f.message.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (
                    3,
                    10,
                    "img-alt",
                    "<img> has no alt attribute (use alt=\"\" for a decorative image)"
                ),
                (
                    3,
                    10,
                    "img-dimensions",
                    "<img> has no width and height, so the page shifts when it loads"
                ),
                (
                    3,
                    25,
                    "duplicate-id",
                    "duplicate id \"a\" (first used at 1:1)"
                ),
            ]
        );
    }

    #[test]
    fn images() {
        assert_eq!(rules("<img src=a>"), [(1, 1, "img-alt")]);
        for ok in [
            "<img alt>",
            "<img alt=''>",
            "<img aria-label=x>",
            "<img title=x>",
            "<img role=presentation>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
    }

    #[test]
    fn image_inputs_need_a_name_and_name_their_parent() {
        for html in [
            "<input type=image src=button.png>",
            "<input type=image alt=''>",
            "<input type=image alt='  '>",
            "<input type=image value=Submit>",
        ] {
            assert_eq!(rules(html), [(1, 1, "img-alt")], "{html}");
        }
        for html in [
            "<input type=image alt=Search>",
            "<input type=IMAGE alt=Search>",
            "<input type=image aria-label=Search>",
            "<input type=image title=Search>",
        ] {
            assert_eq!(rules(html), [], "{html}");
        }
        // It names a link or button around it (no `empty-link`), though it
        // has no business in one.
        assert_eq!(
            rules("<a href=/><input type=image alt=Search></a>"),
            [(1, 11, "nested-interactive")]
        );
        assert_eq!(
            rules("<button><input type=image alt=Search></button>"),
            [(1, 9, "nested-interactive")]
        );
    }

    #[test]
    fn links_and_buttons() {
        assert_eq!(
            rules("<a href=/>\n</a> <a href=/><img alt=''></a> <button></button>"),
            [
                (1, 1, "empty-link"),
                (2, 6, "empty-link"),
                (2, 33, "empty-button")
            ]
        );
        for ok in [
            "<a href=/>x</a>",
            "<a href=/ aria-label=Home></a>",
            "<a href=/ title=Home><svg></svg></a>",
            "<a href=/><img alt=Home></a>",
            "<a href=/><span><b>deep</b></span></a>",
            "<a href=/><svg><title>Home</title></svg></a>",
            "<a name=top></a>",
            "<button aria-labelledby=l></button><p id=l>Go</p>",
            "<input type=button value=Go>",
            "<input type=submit>",
            "<area href=/ alt=Map>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // Hidden content does not name a link.
        assert_eq!(
            rules("<a href=/><span aria-hidden=true>x</span><script>y</script></a>"),
            [(1, 1, "empty-link")]
        );
        assert_eq!(rules("<input type=button>"), [(1, 1, "empty-button")]);
        assert_eq!(rules("<area href=/>"), [(1, 1, "empty-link")]);
    }

    #[test]
    fn id_references_must_resolve() {
        // An `aria-labelledby` that points at nothing names nothing.
        assert_eq!(
            report("<a href=/ aria-labelledby=nothere></a>"),
            [
                (
                    1,
                    1,
                    Level::Error,
                    "empty-link",
                    "<a> link has no text or accessible name".to_string()
                ),
                (
                    1,
                    1,
                    Level::Error,
                    "missing-id-ref",
                    "aria-labelledby refers to id \"nothere\", which does not exist".to_string()
                ),
            ]
        );
        // One existing id is enough to name it; the missing one is reported.
        assert_eq!(
            rules("<img src=x aria-labelledby='gone cap'><p id=cap>A cat</p>"),
            [(1, 1, "missing-id-ref")]
        );
        assert_eq!(
            report("<button aria-describedby='a b a'>x</button>\n<label for=x>X</label>")
                .into_iter()
                .map(|f| (f.0, f.1, f.4))
                .collect::<Vec<_>>(),
            [
                (
                    1,
                    1,
                    "aria-describedby refers to ids \"a\", \"b\", which do not exist".to_string()
                ),
                (
                    2,
                    1,
                    "<label for> refers to id \"x\", which does not exist".to_string()
                ),
            ]
        );
        for ok in [
            "<label for=x>X</label><input id=x>",
            "<input id=x><label for=x>X</label>",
            "<label for=''>X</label><label for=' '>Y</label>",
            "<p id=a>A</p><p id=b>B</p><button aria-describedby=' a  b '>x</button>",
            "<output for=nowhere></output><a aria-labelledby=''></a>",
            // Ids in templates count, both ways: scripts stamp them in.
            "<template><p id=t></p></template><label for=t>T</label>",
            "<template><label for=d>D</label></template><input id=d>",
            // Hidden targets still name things.
            "<a href=/ aria-labelledby=h></a><span id=h hidden>Home</span>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // A long list is checked in linear time, and its message capped.
        let many: String = (0..50_000).map(|i| format!("m{i} m{i} ")).collect();
        let findings = check(&format!("<p aria-describedby='{many}'>x</p>"));
        assert_eq!(findings.len(), 1);
        assert_eq!(
            findings[0].message,
            "aria-describedby refers to ids \"m0\", \"m1\", \"m2\" and 49997 more, \
             which do not exist"
        );
        // `for` is one id, matched exactly (so it labels nothing).
        assert_eq!(
            rules("<label for=' x'>X</label><input id=x>"),
            [(1, 1, "missing-id-ref"), (1, 26, "form-label")]
        );
    }

    #[test]
    fn in_page_links_need_a_target() {
        assert_eq!(
            report("<a href=#nope>x</a>"),
            [(
                1,
                1,
                Level::Warning,
                "missing-anchor",
                "in-page link to \"#nope\" has no target (no such id or <a name>)".to_string()
            )]
        );
        assert_eq!(
            rules("<map><area href='#gone' alt=x></map><a href=' #Ok '>x</a><p id=ok></p>"),
            [(1, 6, "missing-anchor"), (1, 37, "missing-anchor")]
        );
        for ok in [
            "<a href=#>x</a><a href=#top>x</a><a href=#TOP>x</a>",
            "<a href=#/route>x</a><a href='#!/route'>x</a>",
            "<a href='#:~:text=hello'>x</a>",
            "<a href=#s>x</a><section id=s></section>",
            "<h2 id=s>S</h2><a href=#s>x</a>",
            "<a href=#n>x</a><a name=n></a>",
            "<a href='#caf%C3%A9'>x</a><p id=café></p>",
            "<a href='#a%20b'>x</a><a name='a b'></a>",
            "<a href='#100%'>x</a><p id=100%></p>",
            "<a href=page.html#nope>x</a><a href=/#nope>x</a>",
            "<link href=#nope><p id=p data-href=#nope></p>",
            // `#x` resolves against the `<base href>`: another page.
            "<base href=/docs/><a href=#nope>x</a>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // Only `<a name>` is an anchor, not any `name`.
        assert_eq!(
            rules("<a href=#q>x</a><input name=q aria-label=Q>"),
            [(1, 1, "missing-anchor")]
        );
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("plain"), None);
        assert_eq!(percent_decode("caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(percent_decode("a%2"), Some("a%2".to_string()));
        assert_eq!(percent_decode("%zz%41%").as_deref(), Some("%zzA%"));
        assert_eq!(percent_decode("%FF"), None);
        assert_eq!(percent_decode("é%20").as_deref(), Some("é "));
    }

    #[test]
    fn nested_links_are_linear() {
        // An `<a>` closes an open `<a>`, except past a scope boundary such as
        // `<object>`, so these nest 50,000 deep (100,000 elements).
        let html = "<a href=/><object>".repeat(50_000) + "x";
        let findings = check(&html);
        let count = |rule| findings.iter().filter(|f| f.rule == rule).count();
        // Every link but the outermost is also inside another one.
        assert_eq!(
            (count("unclosed-element"), count("nested-interactive")),
            (100_000, 49_999)
        );
        assert_eq!(findings.len(), 149_999);
    }

    #[test]
    fn duplicate_ids() {
        let findings = check("<p id=a></p>\n<p id=b><span id=a></span><i id=a></i></p>");
        let dups: Vec<_> = findings
            .iter()
            .map(|f| (f.line, f.column, f.rule, f.message.as_str()))
            .collect();
        assert_eq!(
            dups,
            [
                (
                    2,
                    9,
                    "duplicate-id",
                    "duplicate id \"a\" (first used at 1:1)"
                ),
                (
                    2,
                    27,
                    "duplicate-id",
                    "duplicate id \"a\" (first used at 1:1)"
                ),
            ]
        );
        assert_eq!(rules("<p id></p><p id></p>"), []);
    }

    #[test]
    fn heading_order() {
        let findings = check("<h1>a</h1><h3>b</h3><h2>c</h2><h3>d</h3><h6>e</h6>");
        let skips: Vec<_> = findings
            .iter()
            .map(|f| (f.column, f.message.as_str()))
            .collect();
        assert_eq!(
            skips,
            [
                (11, "heading level skipped: <h3> after <h1>"),
                (41, "heading level skipped: <h6> after <h3>"),
            ]
        );
    }

    #[test]
    fn template_content_has_its_own_ids_and_headings() {
        for ok in [
            "<template><div id=row></div></template><div id=row></div>",
            "<div id=row></div><template><div id=row></div></template>",
            "<template><p id=a></p></template><template><p id=a></p></template>",
            "<h1>a</h1><template><h4>x</h4></template>",
            "<h1>a</h1><template><h2>x</h2></template><h2>b</h2>",
            "<template><h3>x</h3></template><h1>a</h1><h2>b</h2>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // Within one template (or one nested in it), the checks still apply.
        assert_eq!(
            rules(
                "<template><p id=a></p><p id=a></p><h1>x</h1><h3>y</h3><img>\
                 <template><p id=a></p><h3>z</h3></template></template>"
            ),
            [
                (1, 23, "duplicate-id"),
                (1, 45, "heading-order"),
                (1, 55, "img-alt")
            ]
        );
        // The document's sequence carries on past a template.
        assert_eq!(
            rules("<h1>a</h1><template><h2>x</h2></template><h3>b</h3>"),
            [(1, 42, "heading-order")]
        );
    }

    #[test]
    fn hidden_content_needs_no_name() {
        for ok in [
            "<h1>a</h1><h4 hidden>x</h4>",
            "<h1>a</h1><div aria-hidden=true><h4>x</h4></div><h2>b</h2>",
            "<a href=/x hidden></a>",
            "<div hidden><a href=/x></a><button></button></div>",
            "<img src=x aria-hidden=true>",
            "<img src=x aria-hidden=' TRUE '>",
            "<span aria-hidden=true><img src=x><input type=image></span>",
            "<a href=/ aria-hidden=true><svg></svg></a>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // `aria-hidden=false` hides nothing; ids still have to be unique.
        assert_eq!(
            rules("<img src=x aria-hidden=false><p id=a hidden></p><p id=a></p>"),
            [(1, 1, "img-alt"), (1, 49, "duplicate-id")]
        );
    }

    #[test]
    fn inline_display_none_hides_like_hidden() {
        for ok in [
            "<a href=/ style='display: none'></a>",
            "<div style='color:red; DISPLAY:None !important'><button></button></div>",
            "<span style='visibility:hidden'><img src=x></span>",
            "<noscript><iframe src=x style='display:none;visibility:hidden'></iframe></noscript>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        assert_eq!(
            rules(
                "<a href=/><span style='display:none'>x</span></a><a href=/ style='display:block'></a>"
            ),
            [(1, 1, "empty-link"), (1, 50, "empty-link")]
        );
    }

    #[test]
    fn documents_need_lang_and_title() {
        assert_eq!(
            report("<!doctype html>\n<html><head></head><body></body></html>"),
            [
                (
                    2,
                    1,
                    Level::Error,
                    "html-lang",
                    "<html> has no lang attribute".to_string()
                ),
                (
                    2,
                    7,
                    Level::Error,
                    "missing-title",
                    "document has no <title>".to_string()
                ),
            ]
        );
        let messages = |html: &str| -> Vec<String> {
            findings(html)
                .filter(|f| matches!(f.rule, "html-lang" | "missing-title"))
                .map(|f| format!("{} {} [{}]", f.column, f.message, f.rule))
                .collect()
        };
        assert_eq!(
            messages("<html lang=' '><title> \n</title></html>"),
            [
                "1 <html> has an empty lang attribute [html-lang]",
                "16 <title> is empty [missing-title]"
            ]
        );
        assert_eq!(
            messages("<html lang=en_US><title>x</title></html>"),
            ["1 lang=\"en_US\" is not a language tag (like en or en-US) [html-lang]"]
        );
        // A doctype alone makes a document; with no <html> tag, no lang.
        assert_eq!(
            messages("<!doctype html><p>x"),
            [
                "1 document has no <html> start tag, so no lang attribute [html-lang]",
                "1 document has no <title> [missing-title]"
            ]
        );
        // The <title> in <head>, or the first <html>, carries the finding.
        assert_eq!(
            messages("<head></head><p>x"),
            ["1 document has no <title> [missing-title]"]
        );
        for ok in [
            "<!doctype html><html lang=en><head><title>x</title></head></html>",
            "<html lang=en-US><title>Home</title>",
            "<html lang=de-CH-1996><title>x</title>",
            "<html lang=x-klingon><title>x</title>",
            "<html lang=i-navajo><title>x</title>",
            "<html xml:lang=fr><title>x</title>",
            "<html LANG=EN><TITLE>x</TITLE>",
            // Fragments are not documents.
            "<p>x</p>",
            "<template><html><head></head></html></template><p>x</p>",
            // A <title> in SVG is the drawing's, not the page's, and does
            // not count; this page has its own.
            "<html lang=en><title>Page</title><svg><title>Logo</title></svg>",
        ] {
            assert_eq!(messages(ok), Vec::<String>::new(), "{ok}");
        }
        assert_eq!(
            messages("<html lang=en><svg><title>Logo</title></svg></html>"),
            ["1 document has no <title> [missing-title]"]
        );
        for bad in [
            "e",
            "english_is",
            "en_US",
            "en-",
            "-en",
            "e1",
            "en-toolongsubtag",
        ] {
            assert!(!is_language_tag(bad), "{bad}");
        }
        for good in [
            "en",
            "eng",
            "en-GB",
            "zh-Hant-TW",
            "sgn-BE-FR",
            "x-private",
            "tlh",
        ] {
            assert!(is_language_tag(good), "{good}");
        }
    }

    #[test]
    fn form_controls_need_labels() {
        assert_eq!(
            report("<input>\n<input type=EMAIL><select></select><textarea></textarea>")
                .into_iter()
                .map(|f| (f.0, f.1, f.3, f.4))
                .collect::<Vec<_>>(),
            [
                (1, 1, "form-label", "<input> has no label".to_string()),
                (
                    2,
                    1,
                    "form-label",
                    "<input type=email> has no label".to_string()
                ),
                (2, 19, "form-label", "<select> has no label".to_string()),
                (2, 36, "form-label", "<textarea> has no label".to_string()),
            ]
        );
        for ok in [
            "<label>Name <input></label>",
            "<label><span>Name</span> <select><option>a</option></select></label>",
            "<label for=n>Name</label><input id=n>",
            "<input id=n><label for=n>Name</label>",
            "<label for=n><img alt=Name></label><textarea id=n></textarea>",
            "<input aria-label=Search>",
            "<input aria-labelledby=l><span id=l>Search</span>",
            "<input title=Search>",
            "<input placeholder=Search>",
            "<input type=hidden><input type=submit><input type=reset>",
            "<input type=button value=Go><input type=image alt=Go>",
            "<div hidden><input></div><input aria-hidden=true>",
            "<input style='display:none'>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        for bad in [
            // A label without text, or one for another control.
            "<label><input></label>",
            "<label for=n></label><input id=n>",
            "<label for=m>M</label><input id=m><input id=n>",
            "<input aria-label=' '>",
            "<input placeholder=''>",
            "<input aria-labelledby=nothere>",
        ] {
            assert!(
                rules(bad).contains(&(1, bad.rfind("<input").unwrap_or(0) + 1, "form-label")),
                "{bad}: {:?}",
                rules(bad)
            );
        }
    }

    #[test]
    fn frames_need_titles() {
        assert_eq!(
            report("<iframe src=x></iframe><frame src=y></frame>")
                .into_iter()
                .map(|f| (f.1, f.3, f.4))
                .collect::<Vec<_>>(),
            [
                (1, "iframe-title", "<iframe> has no title".to_string()),
                (24, "iframe-title", "<frame> has no title".to_string()),
                (
                    24,
                    "deprecated-element",
                    "<frame> is obsolete: use <iframe> or CSS".to_string()
                ),
            ]
        );
        for ok in [
            "<iframe title=Map></iframe>",
            "<iframe aria-label=Map></iframe>",
            "<iframe aria-labelledby=c></iframe><p id=c>Map</p>",
            "<iframe hidden></iframe>",
            "<iframe aria-hidden=true></iframe>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        assert_eq!(
            rules("<iframe title=' '></iframe>"),
            [(1, 1, "iframe-title")]
        );
    }

    #[test]
    fn interactive_elements_do_not_nest() {
        assert_eq!(
            report("<a href=/>x <button>b</button></a>"),
            [(
                1,
                13,
                Level::Error,
                "nested-interactive",
                "<button> is inside another interactive element (<a> at 1:1)".to_string()
            )]
        );
        assert_eq!(
            rules(
                "<button>x <a href=/>a</a><input aria-label=i><select aria-label=s></select>\
                 <span tabindex=0>t</span><details><summary>d</summary></details></button>"
            ),
            [
                (1, 11, "nested-interactive"),
                (1, 26, "nested-interactive"),
                (1, 46, "nested-interactive"),
                (1, 76, "nested-interactive"),
                (1, 101, "nested-interactive"),
            ]
        );
        for ok in [
            // A link without href, tabindex=-1, hidden inputs, media without
            // controls: none of them is interactive.
            "<button>x <a>a</a><span tabindex=-1>t</span><input type=hidden></button>",
            "<a href=/>x <video></video><audio></audio><img alt=y></a>",
            "<a>x <button>b</button></a>",
            "<a href=/>x</a><button>b</button>",
            // Template content is a separate fragment.
            "<button>x <template><a href=/>a</a></template></button>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // Only the innermost container is named, and each element once.
        assert_eq!(
            report("<a href=/>x<object><button>b <label>l</label></button></object></a>")
                .into_iter()
                .map(|f| (f.1, f.4))
                .collect::<Vec<_>>(),
            [
                (
                    20,
                    "<button> is inside another interactive element (<a> at 1:1)".to_string()
                ),
                (
                    30,
                    "<label> is inside another interactive element (<button> at 1:20)".to_string()
                ),
            ]
        );
    }

    #[test]
    fn aria_roles_and_attributes_must_exist() {
        assert_eq!(
            report("<div role=buton>x</div>")
                .into_iter()
                .map(|f| (f.3, f.4))
                .collect::<Vec<_>>(),
            [(
                "invalid-role",
                "role \"buton\" is not an ARIA role (did you mean \"button\"?)".to_string()
            )]
        );
        let messages = |html: &str| -> Vec<String> { findings(html).map(|f| f.message).collect() };
        assert_eq!(
            messages("<div role=widget></div><div role='foo  bar'></div><div role=zzzzzz></div>"),
            [
                "role \"widget\" is an abstract ARIA role, not for use in content",
                "role list \"foo\", \"bar\" has no ARIA role",
                "role \"zzzzzz\" is not an ARIA role",
            ]
        );
        assert_eq!(
            messages("<p aria-labeledby=x aria-foo=y>t</p>"),
            [
                "aria-labeledby is not an ARIA attribute (did you mean aria-labelledby?)",
                "aria-foo is not an ARIA attribute",
            ]
        );
        for ok in [
            "<div role=button tabindex=0>x</div>",
            "<div role=BUTTON>x</div>",
            // A fallback after (or before) a valid role is fine.
            "<div role='switch checkbox'>x</div>",
            "<div role='my-widget button'>x</div>",
            "<section role=doc-chapter></section><svg role=graphics-document></svg>",
            "<img alt='' role=presentation><div role=none></div><div role=''></div>",
            "<p aria-describedby=d aria-description=x ARIA-LIVE=polite id=d>x</p>",
            "<p data-aria-x=1 ariax=2>x</p>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        // Long names get no suggestion (and no slow edit distance).
        let long = format!("<p aria-{}=x>t</p>", "y".repeat(100_000));
        assert_eq!(findings(&long).count(), 1);
    }

    #[test]
    fn tabindex_above_zero() {
        assert_eq!(
            report("<div tabindex=3>x</div>"),
            [(
                1,
                1,
                Level::Warning,
                "positive-tabindex",
                "tabindex=3 moves this element ahead in the focus order (use 0 or -1)".to_string()
            )]
        );
        assert_eq!(
            rules("<a href=/ tabindex=' +2x'>a</a><p tabindex=99999999999999999999999>p</p>"),
            [(1, 1, "positive-tabindex"), (1, 32, "positive-tabindex")]
        );
        for ok in [
            "<div tabindex=0>x</div>",
            "<div tabindex=-1>x</div>",
            "<div tabindex=x>x</div>",
            "<div tabindex>x</div>",
            "<div tabindex='-'>x</div>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        assert_eq!(parse_integer(" 12px"), Some(12));
        assert_eq!(parse_integer("-0"), Some(0));
        assert_eq!(parse_integer("+-1"), None);
        assert_eq!(parse_integer("9".repeat(40).as_str()), Some(i64::MAX));
    }

    #[test]
    fn data_tables_need_headers() {
        let grid = "<tr><td>1</td><td>2</td></tr><tr><td>3</td><td>4</td></tr>";
        assert_eq!(
            report(&format!("<table>{grid}</table>")),
            [(
                1,
                1,
                Level::Warning,
                "table-header",
                "<table> of 2 rows and 2 columns has no header cells (<th>); \
                 a layout table takes role=presentation"
                    .to_string()
            )]
        );
        for ok in [
            format!("<table><tr><th>a</th><th>b</th></tr>{grid}</table>"),
            format!("<table><tr><td>a</td><th>b</th></tr>{grid}</table>"),
            format!("<table><tr><td role=columnheader>a</td><td>b</td></tr>{grid}</table>"),
            format!("<table role=presentation>{grid}</table>"),
            format!("<table role=NONE>{grid}</table>"),
            format!("<table hidden>{grid}</table>"),
            // One row, or one column: a list, not a grid.
            "<table><tr><td>1</td><td>2</td></tr></table>".to_string(),
            "<table><tr><td>1</td></tr><tr><td>2</td></tr></table>".to_string(),
            format!("<svg><table>{grid}</table></svg>"),
        ] {
            assert_eq!(rules(&ok), [], "{ok}");
        }
        // A nested table's cells are its own.
        let html =
            format!("<table><tr><th>a</th></tr><tr><td><table>{grid}</table></td></tr></table>");
        assert_eq!(rules(&html), [(1, 35, "table-header")]);
        let html =
            format!("<table><tr><td><table><tr><th>h</th></tr></table></td></tr>{grid}</table>");
        assert_eq!(rules(&html), [(1, 1, "table-header")]);
    }

    #[test]
    fn obsolete_elements() {
        assert_eq!(
            report("<center><font>x</font></center>")
                .into_iter()
                .map(|f| (f.1, f.2, f.4))
                .collect::<Vec<_>>(),
            [
                (
                    1,
                    Level::Warning,
                    "<center> is obsolete: use CSS".to_string()
                ),
                (9, Level::Warning, "<font> is obsolete: use CSS".to_string()),
            ]
        );
        let messages = |html: &str| -> Vec<String> { findings(html).map(|f| f.message).collect() };
        assert_eq!(
            messages("<STRIKE>x</STRIKE><acronym>a</acronym><keygen></keygen>"),
            [
                "<strike> is obsolete: use <s> or <del>",
                "<acronym> is obsolete: use <abbr>",
                "<keygen> is obsolete",
            ]
        );
        for ok in [
            "<svg><font></font></svg>",
            "<math><mi>x</mi></math>",
            "<svg><foreignObject><p>x</p></foreignObject></svg>",
            "<s>x</s><del>y</del><abbr>z</abbr><code>c</code>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
        assert_eq!(
            rules("<svg><foreignObject><center>x</center></foreignObject></svg>"),
            [(1, 21, "deprecated-element")]
        );
    }

    #[test]
    fn image_dimensions() {
        let notes = |html: &str| -> Vec<(usize, String)> {
            check(html)
                .into_iter()
                .filter(|f| f.rule == "img-dimensions")
                .map(|f| {
                    assert_eq!(f.level, Level::Note);
                    (f.column, f.message)
                })
                .collect()
        };
        assert_eq!(
            notes("<img alt=''><img alt='' width=1><img alt='' height=1>"),
            [
                (
                    1,
                    "<img> has no width and height, so the page shifts when it loads".to_string()
                ),
                (
                    13,
                    "<img> has no height, so the page shifts when it loads".to_string()
                ),
                (
                    33,
                    "<img> has no width, so the page shifts when it loads".to_string()
                ),
            ]
        );
        for ok in [
            "<img alt='' width=1 height=1>",
            "<img alt='' style='width: 10px; HEIGHT: 5px'>",
            "<img alt='' width=10 style='height:auto'>",
            "<img alt='' style='aspect-ratio: 16 / 9'>",
            "<img alt='' hidden>",
            "<div style='display:none'><img alt=''></div>",
        ] {
            assert_eq!(notes(ok), [], "{ok}");
        }
        // `max-width` is not `width`.
        assert_eq!(
            notes("<img alt='' style='max-width:100%' height=3>").len(),
            1
        );
    }

    #[test]
    fn buttons_in_forms_need_a_type() {
        assert_eq!(
            report("<form><button>Go</button><button type=bogus>x</button></form>"),
            [
                (
                    1,
                    7,
                    Level::Note,
                    "button-type",
                    "<button> in a form has no type, so it submits the form \
                     (add type=submit or type=button)"
                        .to_string()
                ),
                (
                    1,
                    26,
                    Level::Note,
                    "button-type",
                    "<button type=\"bogus\"> is no button type, so it submits the form".to_string()
                ),
            ]
        );
        assert_eq!(rules("<button form=f>Go</button>"), [(1, 1, "button-type")]);
        for ok in [
            "<button>Go</button>",
            "<form><button type=submit>a</button><button type=' RESET '>b</button>\
             <button type=button>c</button></form>",
            "<form><template><button>x</button></template></form>",
        ] {
            assert_eq!(rules(ok), [], "{ok}");
        }
    }

    #[test]
    fn new_tabs_to_other_sites() {
        let messages = |html: &str| -> Vec<(usize, String)> {
            findings(html).map(|f| (f.column, f.message)).collect()
        };
        let unsafe_link = "target=_blank without rel=noopener: in older browsers the page it \
                           opens can navigate this one";
        assert_eq!(
            messages(
                "<a href=https://x.example/ target=_blank>x</a>\
                 <area href=HTTP://x alt=x target=_Blank>\
                 <a href=//x.example target=_blank rel='nofollow opener'>x</a>"
            ),
            [
                (1, unsafe_link.to_string()),
                (47, unsafe_link.to_string()),
                (
                    87,
                    "rel=opener lets the page that target=_blank opens navigate this one"
                        .to_string()
                ),
            ]
        );
        for ok in [
            "<a href=https://x target=_blank rel=noopener>x</a>",
            "<a href=https://x target=_blank rel='external NoReferrer'>x</a>",
            "<a href=/x target=_blank>x</a><a href=x.html target=_blank>x</a>",
            "<a href=https://x target=_self>x</a><a href=https://x>x</a>",
            "<a href=mailto:a@x target=_blank>x</a>",
        ] {
            assert_eq!(messages(ok), [], "{ok}");
        }
        // `<base target=_blank>` opens every link in a new tab.
        assert_eq!(
            messages(
                "<base target=_blank><a href=https://x>x</a><a href=https://y target=_top>y</a>"
            )
            .len(),
            1
        );
    }

    #[test]
    fn check_links_against_files() {
        let dir = std::env::temp_dir().join(format!("domq-lint-links-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("site/sub")).expect("mkdir");
        std::fs::write(dir.join("site/ok.html"), "<p id=here>x</p>").expect("write");
        std::fs::write(dir.join("site/sub/index.html"), "").expect("write");
        let page = dir.join("site/page.html");
        let page = page.to_str().expect("a UTF-8 path");
        let html = "<a href=ok.html>a</a><a href=gone.html>b</a>\n<a href=sub/>c</a>\
                    <a href='ok.html#here'>d</a><a href='ok.html#gone'>e</a>\n\
                    <!-- domq-disable-next-line broken-link -->\n<img src=gone.png alt=''>";
        let mut site = Site::new(None, None);
        let found: Vec<_> = check_page(html, Some((page, &mut site)))
            .into_iter()
            .filter(|f| f.rule != "img-dimensions")
            .map(|f| (f.line, f.column, f.level, f.rule))
            .collect();
        assert_eq!(
            found,
            [
                (1, 22, Level::Error, "broken-link"),
                (2, 47, Level::Warning, "missing-anchor")
            ]
        );
        // Without a file, links are not checked.
        assert_eq!(rules(html), [(3, 1, "unused-suppression")]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn suppress_the_next_line() {
        let html = "<!-- domq-disable-next-line img-alt -->\n<img src=a><img src=b>\n<img src=c>";
        assert_eq!(rules(html), [(3, 1, "img-alt")]);
        // Several rules, commas or spaces, a reason after `--`; none: all.
        assert_eq!(
            rules(
                "<!--domq-disable-next-line img-alt,empty-link  heading-order -- legacy -->\n\
                 <a href=/><img src=a></a><h1>a</h1><h3>b</h3>"
            ),
            []
        );
        assert_eq!(
            rules(
                "<!-- domq-disable-next-line -->\n<a href=/></a><button></button>\n<button></button>"
            ),
            [(3, 1, "empty-button")]
        );
        // The line after the comment's last line, wherever it starts.
        assert_eq!(
            rules("<p>x</p> <!--\n domq-disable-next-line\n empty-link -->\n<a href=/></a>"),
            []
        );
        // A finding is where its element starts: an element that starts on
        // the line before is not covered.
        assert_eq!(
            rules("<a href=/\n><!-- domq-disable-next-line empty-link -->\n</a>"),
            [(1, 1, "empty-link"), (2, 2, "unused-suppression")]
        );
    }

    #[test]
    fn suppress_a_region() {
        let html = "<!-- domq-disable img-alt -->\n<img src=a>\n<img src=b>\n\
                    <!-- domq-enable img-alt -->\n<img src=c>";
        assert_eq!(rules(html), [(5, 1, "img-alt")]);
        // Without an enable, to the end of the file; end-of-input findings too.
        assert_eq!(
            rules("<div>\n<!-- domq-disable -->\n<img src=a><button></button>"),
            [(1, 1, "unclosed-element")]
        );
        assert_eq!(rules("<!-- domq-disable -->\n<div><img src=a>"), []);
        // Enabling one rule inside a region of every rule, then all.
        assert_eq!(
            rules(
                "<!-- domq-disable -->\n<img src=a><button></button>\n\
                 <!-- domq-enable empty-button -->\n<img src=b><button></button>\n\
                 <!-- domq-enable -->\n<img src=c>"
            ),
            [(4, 12, "empty-button"), (6, 1, "img-alt")]
        );
        // Regions per rule end separately.
        assert_eq!(
            rules(
                "<!-- domq-disable img-alt empty-button -->\n<img src=a><button></button>\n\
                 <!-- domq-enable empty-button -->\n<img src=b><button></button>"
            ),
            [(4, 12, "empty-button")]
        );
        // `domq-enable` with nothing disabled does nothing.
        assert_eq!(
            rules("<!-- domq-enable -->\n<img src=a>"),
            [(2, 1, "img-alt")]
        );
        // Only `domq-` comments in `<!-- -->` count, and only whole words.
        for html in [
            "<!-- domq-disabled -->\n<img src=a>",
            "<!-- note: domq-disable -->\n<img src=a>",
            "<p title='<!-- domq-disable -->'></p>\n<img src=a>",
            "<script>// <!-- domq-disable --></script>\n<img src=a>",
        ] {
            assert_eq!(rules(html), [(2, 1, "img-alt")], "{html}");
        }
    }

    #[test]
    fn unused_suppressions_are_notes() {
        assert_eq!(
            report(
                "<!-- domq-disable-next-line img-alt, empty-link -->\n<img src=a>\n\
                 <!-- domq-disable heading-order -->\n<p>x</p>\n<!-- domq-disable -->"
            ),
            [
                (
                    1,
                    1,
                    Level::Note,
                    "unused-suppression",
                    "domq-disable-next-line empty-link suppresses nothing".to_string()
                ),
                (
                    3,
                    1,
                    Level::Note,
                    "unused-suppression",
                    "domq-disable heading-order suppresses nothing".to_string()
                ),
                (
                    5,
                    1,
                    Level::Note,
                    "unused-suppression",
                    "domq-disable suppresses nothing".to_string()
                ),
            ]
        );
        let messages = |html: &str| -> Vec<String> { findings(html).map(|f| f.message).collect() };
        assert_eq!(
            messages("<!-- domq-disable img-alts -->\n<!-- domq-enable foo, bar, baz, qux -->"),
            [
                "domq-disable names unknown rule \"img-alts\" (did you mean \"img-alt\"?)",
                "domq-enable names unknown rules \"foo\", \"bar\", \"baz\" and 1 more",
            ]
        );
        // Only unknown names: it suppresses nothing (it is not "every rule").
        assert_eq!(
            rules("<!-- domq-disable-next-line nope -->\n<img src=a>"),
            [(1, 1, "unused-suppression"), (2, 1, "img-alt")]
        );
        // A suppression that covers a finding is used, whatever --allow says
        // later: whether it is used depends on the file alone.
        assert_eq!(
            rules("<!-- domq-disable-next-line img-dimensions -->\n<img alt=''>"),
            []
        );
        // Many comments and findings: one pass.
        let many = "<!-- domq-disable-next-line img-alt -->\n<img src=a>\n".repeat(20_000);
        assert_eq!(rules(&many), []);
        let many = "<!-- domq-disable img-alt --><img src=a><!-- domq-enable -->".repeat(20_000);
        assert_eq!(rules(&many), []);
    }

    #[test]
    fn config_files() {
        assert_eq!(
            parse_config(
                "\u{feff}# levels\n\nimg-alt = off\n  heading-order=ERROR # strict\n\
                 button-type = warning\nimg-alt = note\n"
            ),
            Ok(vec![
                ("img-alt", None),
                ("heading-order", Some(Level::Error)),
                ("button-type", Some(Level::Warning)),
                ("img-alt", Some(Level::Note)),
            ])
        );
        assert_eq!(parse_config(""), Ok(vec![]));
        assert_eq!(
            parse_config("img-alt = off\nimg-alts = off"),
            Err((
                2,
                "unknown lint rule 'img-alts' (did you mean 'img-alt'?)".to_string()
            ))
        );
        assert_eq!(
            parse_config("img-alt = warn"),
            Err((
                1,
                "level must be off, note, warning or error, not 'warn'".to_string()
            ))
        );
        assert_eq!(
            parse_config("\n\nimg-alt off"),
            Err((3, "expected 'RULE = LEVEL', not 'img-alt off'".to_string()))
        );
        assert_eq!(
            unknown_rule(&"x".repeat(100)),
            format!("unknown lint rule '{}…'", "x".repeat(40))
        );
    }

    #[test]
    fn omitted_optional_end_tags_are_notes() {
        let html = "<ul><li>a<li>b</ul>\n<table><tr><td>1<td>2</table><p>x<div></div>";
        let got = report(html);
        assert!(got.iter().all(|f| f.2 == Level::Note), "{got:?}");
        let got: Vec<_> = got.iter().map(|f| (f.0, f.1, f.4.as_str())).collect();
        assert_eq!(
            got,
            [
                (1, 10, "<li> implicitly closed by <li>"),
                (1, 15, "<li> implicitly closed by </ul>"),
                (2, 17, "<td> implicitly closed by <td>"),
                (2, 22, "<td><tr> implicitly closed by </table>"),
                (2, 34, "<p> implicitly closed by <div>"),
            ]
        );
        assert_eq!(
            report("<html lang=en><title>t</title><body><p>x"),
            [(
                1,
                41,
                Level::Note,
                "implicitly-closed",
                "<p><body><html> implicitly closed by the end of input".to_string()
            )]
        );
    }

    #[test]
    fn missing_required_end_tags_are_warnings() {
        assert_eq!(
            report("<div>\n  <b><i>x</b>\n<h1>T<h2>U</h2>"),
            [
                (
                    1,
                    1,
                    Level::Warning,
                    "unclosed-element",
                    "<div> is never closed".to_string()
                ),
                (
                    2,
                    10,
                    Level::Warning,
                    "mismatched-end-tag",
                    "missing </i> before </b> (<i> opened at 2:6)".to_string()
                ),
                (
                    3,
                    6,
                    Level::Warning,
                    "unclosed-element",
                    "missing </h1> before <h2> (<h1> opened at 3:1)".to_string()
                ),
            ]
        );
        // Void and self-closing elements were never open.
        assert_eq!(
            rules("<p>x<img>"),
            [(1, 5, "img-alt"), (1, 10, "implicitly-closed")]
        );
        assert_eq!(rules("<svg><path d=M0/>"), [(1, 1, "unclosed-element")]);
        // An ancestor ending in a self-closing child is still open.
        assert_eq!(rules("<div><br/>"), [(1, 1, "unclosed-element")]);
        assert_eq!(rules("<div><x/>"), [(1, 1, "unclosed-element")]);
        // A mix: only the required end tags are named.
        assert_eq!(
            report("<ol><li><span>x</ol>"),
            [(
                1,
                16,
                Level::Warning,
                "mismatched-end-tag",
                "missing </span> before </ol> (<span> opened at 1:9)".to_string()
            )]
        );
    }

    #[test]
    fn other_parse_errors() {
        assert_eq!(
            report("<p>a</p></div>\n<p>&bogus;</p><!x>"),
            [
                (
                    1,
                    9,
                    Level::Warning,
                    "stray-end-tag",
                    "stray end tag with no matching open element: </div>".to_string()
                ),
                (
                    2,
                    4,
                    Level::Note,
                    "unknown-entity",
                    "unknown character reference left verbatim".to_string()
                ),
                (
                    2,
                    15,
                    Level::Warning,
                    "bogus-comment",
                    "bogus comment".to_string()
                ),
            ]
        );
        assert_eq!(
            rules("<p>x<!-- open"),
            [(1, 5, "unterminated-comment"), (1, 14, "implicitly-closed")]
        );
    }

    #[test]
    fn long_closing_lists_are_capped() {
        let html = format!("<body>{}x</body>", "<b>".repeat(10_000));
        let findings = check(&html);
        assert_eq!(findings.len(), 1);
        assert_eq!(
            findings[0].message,
            "missing </b></b></b> and 9997 more before </body> (<b> opened at 1:30004)"
        );
    }

    #[test]
    fn never_panics_on_prefixes() {
        let html = "<!doctype html>\r<html><body><h3 id=a>é<a href=x><img></a>\n<div id=a>\
                    <b><i>&bogus;</b><table><tr><td>1<td></table><!-- c --><svg><path/>\
                    </div></p><button><input type=button value=''><h1>x<h2>y</h2><!x><x/";
        for (end, _) in html.char_indices() {
            let _ = check(&html[..end]);
        }
        let _ = check(html);
    }

    #[test]
    fn rules_are_registered_and_documented() {
        let html = "<!doctype html>\r<html><body><h3 id=a>é<a href=x><img></a>\n<div id=a>\
                    <b><i>&bogus;</b><table><tr><td>1<td></table><!-- c --><svg><path/>\
                    </div></p><button><input type=button value=''><h1>x<h2>y</h2><!x>\
                    <h4>z</h4><p =x>&copy 2026<input type=image><label for=no>l</label>\
                    <a href=#no>n</a><input><iframe></iframe><a href=/><button>b</button></a>\
                    <p role=buton aria-labeledby=x tabindex=1>p</p><table><tr><td>1<td>2<tr>\
                    <td>3<td>4</table><center>c</center><form><button>f</button></form>\
                    <a href=https://example.com/ target=_blank>e</a>\
                    <!-- domq-disable-next-line img-alt --><![CDATA[x<div><x";
        let mut seen: Vec<&str> = Vec::new();
        for f in (0..=html.len())
            .filter_map(|end| html.get(..end))
            .flat_map(check)
        {
            let registered = rule(f.rule).map(|r| r.level);
            assert_eq!(registered, Some(f.level), "{}", f.rule);
            seen.push(f.rule);
        }
        seen.sort_unstable();
        seen.dedup();
        // All occur above but the catch-all `parse-error` and
        // `unexpected-eof`, which the parser does not report today, and
        // `broken-link`, which needs a file (`check_links_against_files`).
        assert_eq!(seen.len(), RULES.len() - 3, "{seen:?}");
        for (i, r) in RULES.iter().enumerate() {
            assert!(crate::args::LINT_HELP.contains(r.name), "{}", r.name);
            assert!(
                RULES[..i].iter().all(|other| other.name != r.name),
                "{} is listed twice",
                r.name
            );
        }
    }

    #[test]
    fn sarif_log() {
        use crate::json::{Value, parse};
        let array = |v: Option<&Value>| match v {
            Some(Value::Array(items)) => items.clone(),
            other => panic!("not an array: {other:?}"),
        };
        let string = |v: &Value, path: &[&str]| -> String {
            let mut v = v;
            for key in path {
                v = v
                    .get(key)
                    .unwrap_or_else(|| panic!("no {key} in {}", v.to_json()));
            }
            v.as_str()
                .unwrap_or_else(|| panic!("{path:?} is no string"))
                .to_string()
        };
        let number = |v: &Value, path: &[&str]| -> String {
            let mut v = v;
            for key in path {
                v = v
                    .get(key)
                    .unwrap_or_else(|| panic!("no {key} in {}", v.to_json()));
            }
            match v {
                Value::Number(n) => n.clone(),
                other => panic!("{path:?} is no number: {other:?}"),
            }
        };
        let checked = [
            Checked {
                name: "./site/a b.html".to_string(),
                findings: check("<h1>a</h1>\n  <h3>é</h3><img width=1 height=1>"),
            },
            Checked {
                name: "clean.html".to_string(),
                findings: Vec::new(),
            },
        ];
        let log = parse(&sarif_report(&checked)).expect("SARIF is JSON");
        assert_eq!(
            string(&log, &["$schema"]),
            "https://json.schemastore.org/sarif-2.1.0.json"
        );
        assert_eq!(string(&log, &["version"]), "2.1.0");
        let runs = array(log.get("runs"));
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!(string(run, &["tool", "driver", "name"]), "domq");
        assert_eq!(
            string(run, &["tool", "driver", "version"]),
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(string(run, &["columnKind"]), "unicodeCodePoints");
        let rules = array(run.get("tool").and_then(|t| t.get("driver")?.get("rules")));
        assert_eq!(rules.len(), RULES.len());
        for (rule, r) in rules.iter().zip(RULES) {
            assert_eq!(string(rule, &["id"]), r.name);
            assert_eq!(string(rule, &["shortDescription", "text"]), r.summary);
            assert_eq!(
                string(rule, &["defaultConfiguration", "level"]),
                r.level.as_str()
            );
        }
        let results = array(run.get("results"));
        let got: Vec<_> = results
            .iter()
            .map(|r| {
                let location = &array(r.get("locations"))[0];
                let physical = location.get("physicalLocation").expect("physical");
                let index: usize = number(r, &["ruleIndex"]).parse().expect("index");
                assert_eq!(RULES[index].name, string(r, &["ruleId"]));
                (
                    string(r, &["ruleId"]),
                    string(r, &["level"]),
                    string(r, &["message", "text"]),
                    string(physical, &["artifactLocation", "uri"]),
                    number(physical, &["region", "startLine"]),
                    number(physical, &["region", "startColumn"]),
                )
            })
            .collect();
        let row = |rule: &str, level: &str, message: &str, line: &str, column: &str| {
            (
                rule.to_string(),
                level.to_string(),
                message.to_string(),
                "site/a%20b.html".to_string(),
                line.to_string(),
                column.to_string(),
            )
        };
        assert_eq!(
            got,
            [
                row(
                    "heading-order",
                    "warning",
                    "heading level skipped: <h3> after <h1>",
                    "2",
                    "3"
                ),
                row(
                    "img-alt",
                    "error",
                    "<img> has no alt attribute (use alt=\"\" for a decorative image)",
                    "2",
                    // Code points: the `é` counts once.
                    "13"
                ),
            ]
        );
        // No findings: still a valid log, with no results.
        let empty = parse(&sarif_report(&[])).expect("SARIF is JSON");
        let runs = array(empty.get("runs"));
        assert!(array(runs[0].get("results")).is_empty());
    }

    #[test]
    fn artifact_uris() {
        for (name, uri) in [
            ("index.html", "index.html"),
            ("./public/a.html", "public/a.html"),
            (".//a.html", "a.html"),
            ("../x/a.html", "../x/a.html"),
            ("public/a b#1?.html", "public/a%20b%231%3F.html"),
            ("café/ü.html", "caf%C3%A9/%C3%BC.html"),
            ("a:b.html", "a%3Ab.html"),
            ("100%.html", "100%25.html"),
            ("/srv/site/a.html", "file:///srv/site/a.html"),
            ("<stdin>", "%3Cstdin%3E"),
        ] {
            assert_eq!(artifact_uri(name), uri, "{name}");
        }
        if cfg!(windows) {
            assert_eq!(artifact_uri(r"C:\site\a.html"), "file:///C:/site/a.html");
            assert_eq!(artifact_uri(r"public\a.html"), "public/a.html");
        }
    }

    #[test]
    fn clean_document() {
        assert_eq!(
            check(
                "<!doctype html><html lang=en><head><title>x</title></head>\
                 <body><h1>Hi</h1><p>ok</p></body></html>"
            ),
            []
        );
    }

    #[test]
    fn end_tag_detection() {
        let ends = |src: &str, range: Range<usize>, tag: &str| {
            ends_with_end_tag(src, &end_tag_opens(src), range, tag)
        };
        let src = "<p>x</P ><div>y</div>é<b>z";
        assert!(ends(src, 0..9, "p"));
        assert!(ends(src, 9..21, "div"));
        assert!(!ends(src, 23..src.len(), "b"));
        assert!(!ends(src, 3..4, "p"));
        assert!(!ends(src, 0..500, "p"));
        // The `</` must be inside the range.
        assert!(!ends(src, 5..9, "p"));
        // Any amount of whitespace, attributes, a `/`, quoted `>`s.
        let spaced = format!("<p>x</p{}>", " \n\t".repeat(20));
        assert!(ends(&spaced, 0..spaced.len(), "p"));
        for src in [
            "<p>x</p class=a>",
            "<p>x</p/>",
            "<p>x</p title=\"a>b\" x='>'>",
            "<p>x</p foo's>",
        ] {
            assert!(ends(src, 0..src.len(), "p"), "{src}");
        }
        // A `>` missing at the end of input, but not elsewhere.
        assert!(ends("<p>x</p", 0..7, "p"));
        assert!(ends("<p>x</p  ", 0..9, "p"));
        assert!(!ends("<p>x</p<b>", 0..7, "p"));
        // Another name, or text after the end tag.
        for src in [
            "<p>x</pre>",
            "<p>x</px>",
            "<p>x</ p>",
            "<p>x</p><br>",
            "<p>x</p>y",
        ] {
            assert!(!ends(src, 0..src.len(), "p"), "{src}");
        }
    }

    #[test]
    fn end_tags_with_junk_close_their_element() {
        // An end tag cut off by the end of input still closes its element.
        assert_eq!(
            report("<div><span>x</span"),
            [
                (
                    1,
                    1,
                    Level::Warning,
                    "unclosed-element",
                    "<div> is never closed".to_string()
                ),
                (
                    1,
                    13,
                    Level::Warning,
                    "unterminated-tag",
                    "unterminated tag".to_string()
                ),
            ]
        );
        // Attributes, a `/` or lots of whitespace in an end tag.
        let spaces = " ".repeat(40);
        for end_tag in [
            "</span foo>",
            "</span/>",
            "</SPAN\n>",
            &format!("</span{spaces}>"),
        ] {
            let html = format!("<ul><li><span>x{end_tag}<li>y</ul>");
            let got = report(&html);
            assert!(got.iter().all(|f| f.2 == Level::Note), "{html}: {got:?}");
        }
        // Of nested elements ending together, the end tag is the inner one's.
        assert_eq!(
            report("<div><div>x</div>"),
            [(
                1,
                1,
                Level::Warning,
                "unclosed-element",
                "<div> is never closed".to_string()
            )]
        );
        assert_eq!(
            rules("<div><div>x</div"),
            [(1, 1, "unclosed-element"), (1, 12, "unterminated-tag")]
        );
    }

    #[test]
    fn tags_at_offsets() {
        assert_eq!(tag_at("x<LI class=a>", 1).as_deref(), Some("<li>"));
        assert_eq!(tag_at("</my-el>", 0).as_deref(), Some("</my-el>"));
        assert_eq!(tag_at("< b", 0), None);
        assert_eq!(tag_at("<", 0), None);
        assert_eq!(tag_at("é", 1), None);
    }
}
