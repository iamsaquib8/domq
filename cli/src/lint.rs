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

use domq::{Dom, ErrorKind, LineIndex, NodeRef, ParseError};

use crate::args::{LintFormat, LintOptions};
use crate::json;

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
];

/// The rule called `name`.
pub fn rule(name: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.name == name)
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
struct Raw {
    at: usize,
    level: Level,
    rule: &'static str,
    message: String,
    /// A related offset and its label, appended to the message as
    /// "(LABEL LINE:COL)".
    related: Option<(usize, String)>,
}

impl Raw {
    fn new(at: usize, level: Level, rule: &'static str, message: String) -> Raw {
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
    // `--allow` / `--deny`: the last one for a rule wins.
    let levels: HashMap<&str, Option<Level>> = opts.levels.iter().copied().collect();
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
        let findings = check(&html)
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
pub fn check(src: &str) -> Vec<Finding> {
    let dom = domq::parse(src);
    let order: Vec<NodeRef<'_>> = dom
        .roots()
        .flat_map(|root| std::iter::once(root).chain(root.descendants()))
        .collect();
    let mut raw = Vec::new();
    check_elements(&dom, &order, &mut raw);
    check_parse_errors(src, &dom, &order, &mut raw);
    // Stable: findings at one offset keep their check order.
    raw.sort_by_key(|f| f.at);

    let index = LineIndex::new(src);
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

    // Per node, top-down: the `<template>` whose content it is (that content
    // is a separate fragment, with its own ids and heading sequence), or
    // `DOCUMENT`; and whether it is in a `hidden` / `aria-hidden` subtree.
    const DOCUMENT: usize = usize::MAX;
    let mut scope = vec![DOCUMENT; dom.len()];
    let mut hidden = vec![false; dom.len()];
    for node in order {
        let (in_scope, in_hidden) = node.parent().map_or((DOCUMENT, false), |p| {
            let i = p.id().index();
            let in_scope = if p.tag_name() == Some("template") {
                i
            } else {
                scope.get(i).copied().unwrap_or(DOCUMENT)
            };
            (in_scope, hidden.get(i).copied().unwrap_or(false))
        });
        let i = node.id().index();
        if let Some(slot) = scope.get_mut(i) {
            *slot = in_scope;
        }
        if let Some(slot) = hidden.get_mut(i) {
            *slot = in_hidden || hides_subtree(*node);
        }
    }
    let has_base = order.iter().any(|n| {
        n.tag_name() == Some("base")
            && n.has_attr("href")
            && scope.get(n.id().index()).copied().unwrap_or(DOCUMENT) == DOCUMENT
    });

    let mut ids: HashMap<(usize, &str), usize> = HashMap::new();
    let mut last_heading: HashMap<usize, u8> = HashMap::new();
    for node in order {
        let Some(tag) = node.tag_name() else {
            continue;
        };
        let at = start(*node);
        let i = node.id().index();
        let in_scope = scope.get(i).copied().unwrap_or(DOCUMENT);
        // Content nobody sees or hears needs no name, and is no heading.
        if !hidden.get(i).copied().unwrap_or(false) {
            let has_name = named.get(i).copied().unwrap_or(false);
            if let Some((rule, message)) = missing_name(*node, tag, has_name, &targets) {
                out.push(Raw::new(at, Level::Error, rule, message));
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
    }
}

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
    // At most a few (an attribute can list thousands).
    let quoted = |ids: &[&str]| -> String {
        const SHOWN: usize = 3;
        let shown: Vec<String> = ids.iter().take(SHOWN).map(|id| format!("{id:?}")).collect();
        let mut s = shown.join(", ");
        if ids.len() > SHOWN {
            s.push_str(&format!(" and {} more", ids.len() - SHOWN));
        }
        s
    };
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
fn is_anchor(fragment: &str) -> bool {
    !(fragment.is_empty()
        || fragment.eq_ignore_ascii_case("top")
        || fragment.starts_with(['/', '!'])
        || fragment.starts_with(":~:"))
}

/// `s` with its `%XX` escapes decoded, when it has any and the result is
/// UTF-8.
fn percent_decode(s: &str) -> Option<String> {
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

/// Elements that hide themselves and all their content: `hidden`, or
/// `aria-hidden=true` (hidden from assistive technology).
fn hides_subtree(node: NodeRef<'_>) -> bool {
    node.has_attr("hidden")
        || node
            .attr("aria-hidden")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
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

    fn rules(html: &str) -> Vec<(usize, usize, &'static str)> {
        check(html)
            .into_iter()
            .map(|f| (f.line, f.column, f.rule))
            .collect()
    }

    fn report(html: &str) -> Vec<(usize, usize, Level, &'static str, String)> {
        check(html)
            .into_iter()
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
            "<a href=/><input type=image alt=Search></a>",
            "<button><input type=image alt=Search></button>",
        ] {
            assert_eq!(rules(html), [], "{html}");
        }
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
        // `for` is one id, matched exactly.
        assert_eq!(
            rules("<label for=' x'>X</label><input id=x>"),
            [(1, 1, "missing-id-ref")]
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
            rules("<a href=#q>x</a><input name=q>"),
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
        assert_eq!(findings.len(), 100_000);
        assert!(findings.iter().all(|f| f.rule == "unclosed-element"));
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
            report("<html><body><p>x"),
            [(
                1,
                17,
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
                    <a href=#no>n</a><![CDATA[x<div><x";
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
        // `unexpected-eof`, which the parser does not report today.
        assert_eq!(seen.len(), RULES.len() - 2, "{seen:?}");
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
                findings: check("<h1>a</h1>\n  <h3>é</h3><img>"),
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
