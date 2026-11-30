//! `domq man`: the man page, as roff, made from the `--help` texts (and
//! shell completions' descriptions, from the same entries), so it says what
//! they say and cannot fall behind them.

use crate::args::{self, Opt};

/// One `-a, --attribute <NAME>   Description` entry of a help text.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    /// `-a, --attribute <NAME>`.
    pub term: String,
    /// The description, its lines joined with spaces.
    pub description: String,
}

/// The number of spaces `line` starts with.
fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Whether `line` starts an option entry: a `-` in the option column (4
/// spaces in, or 8 for an option without a short form).
fn is_entry(line: &str) -> bool {
    matches!(indent(line), 4 | 8) && line.trim_start().starts_with('-')
}

/// An entry line's term and the start of its description, which a gap of
/// two or more spaces separates.
fn split_entry(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.find("  ") {
        Some(at) => (
            line.get(..at).unwrap_or(line),
            line.get(at..).unwrap_or("").trim(),
        ),
        None => (line, ""),
    }
}

/// `text`, then `more` after a space.
fn join(text: &mut String, more: &str) {
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(more);
}

/// The option entries in `help`, in order. A description continues on the
/// lines indented past the option column.
pub fn entries(help: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut open = false;
    for line in help.lines() {
        if is_entry(line) {
            let (term, description) = split_entry(line);
            entries.push(Entry {
                term: term.to_string(),
                description: description.to_string(),
            });
            open = true;
        } else if open && indent(line) > 8 {
            if let Some(entry) = entries.last_mut() {
                join(&mut entry.description, line.trim());
            }
        } else {
            open = false;
        }
    }
    entries
}

/// The first clause of `opt`'s description in `help`, for a completion
/// menu: "Print this attribute of each match" out of "Print this attribute
/// of each match (skips matches without it). With no selector, …".
pub fn summary(help: &str, opt: &Opt) -> Option<String> {
    let long = format!("--{}", opt.long);
    let entry = entries(help).into_iter().find(|e| {
        e.term
            .split([' ', ','])
            .any(|word| word == long || word.split('=').next() == Some(&long))
    })?;
    let text = entry.description.as_str();
    // The values follow a colon ("Link style for -m/--markdown: inline
    // (default), …"); a parenthesis after the first few words is an aside.
    // A full stop ends a sentence, but not an ellipsis ("href/src/... URLs").
    let full_stop = text
        .match_indices(". ")
        .map(|(at, _)| at)
        .find(|&at| !text.get(..at).is_some_and(|before| before.ends_with('.')));
    let ends = ["; "]
        .into_iter()
        .chain((!opt.choices.is_empty()).then_some(": "))
        .filter_map(|end| text.find(end))
        .chain(full_stop)
        .chain(text.find(" (").filter(|&at| at >= 12));
    let end = ends.min().unwrap_or(text.len());
    let summary = text.get(..end).unwrap_or(text).trim_end_matches('.');
    (!summary.is_empty()).then(|| summary.to_string())
}

/// `text` escaped for roff: backslashes, hyphens (as `\-`, so options can
/// be copied), quotes and non-ASCII characters, and a leading `.` or `'`
/// that would make the line a request.
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\e"),
            '-' => out.push_str("\\-"),
            '\'' => out.push_str("\\(aq"),
            '`' => out.push_str("\\(ga"),
            c if c.is_ascii() => out.push(c),
            c => out.push_str(&format!("\\[u{:04X}]", u32::from(c))),
        }
    }
    if out.starts_with('.') {
        out.insert_str(0, "\\&");
    }
    out
}

/// An entry's term with options in bold and values in italics.
fn term(term: &str) -> String {
    term.split(' ')
        .map(|word| {
            let (word, comma) = match word.strip_suffix(',') {
                Some(word) => (word, ","),
                None => (word, ""),
            };
            if word.starts_with('-') {
                format!("\\fB{}\\fR{comma}", esc(word))
            } else if word.starts_with('<') {
                format!("\\fI{}\\fR{comma}", esc(word))
            } else {
                format!("{}{comma}", esc(word))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether `line` heads a section: `EXAMPLES:`, `INPUT / OUTPUT:`, or
/// `OUTPUT (default: …`, which runs on to a line ending in `:`.
fn is_header(line: &str) -> bool {
    let first = line.split([' ', ':', '(']).next().unwrap_or("");
    indent(line) == 0 && first.len() > 1 && first.chars().all(|c| c.is_ascii_uppercase())
}

/// `Exit codes: 0 success…` → `("Exit codes", "0 success…")`: a paragraph
/// that starts with a short capitalised label.
fn labelled(paragraph: &str) -> Option<(&str, &str)> {
    let (label, text) = paragraph.split_once(": ")?;
    let words = label.split(' ').count();
    let capitalised = label.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    (capitalised && words <= 2 && label.chars().all(|c| c.is_ascii_alphabetic() || c == ' '))
        .then_some((label, text))
}

/// Whether a run of lines is prose to fill, rather than examples or a table
/// to keep as written: one indented paragraph of sentences.
fn is_prose(run: &[&str]) -> bool {
    let starts_capitalised = run
        .first()
        .and_then(|line| line.trim_start().chars().next())
        .is_some_and(|c| c.is_ascii_uppercase());
    let ends_sentence = run
        .last()
        .is_some_and(|line| line.ends_with('.') || line.ends_with(':'));
    starts_capitalised
        && ends_sentence
        && run
            .iter()
            .all(|line| indent(line) == 4 && !line.trim().contains("  "))
}

/// `text` with its first letter capitalised.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .into_iter()
        .chain(chars)
        .collect()
}

/// A roff document being written.
#[derive(Default)]
struct Roff {
    out: String,
    /// Right after a heading, where a paragraph needs no `.PP`.
    heading: bool,
}

impl Roff {
    fn heading(&mut self, level: &str, title: &str) {
        self.out.push_str(&format!(".{level} \"{}\"\n", esc(title)));
        self.heading = true;
    }

    /// Start a paragraph, unless one starts with the section.
    fn paragraph_break(&mut self) {
        if !self.heading {
            self.out.push_str(".PP\n");
        }
        self.heading = false;
    }

    /// `text`, escaped, as filled lines of about 80 bytes at most.
    fn filled(&mut self, text: &str) {
        let mut line = String::new();
        for word in esc(text).split(' ').filter(|w| !w.is_empty()) {
            if !line.is_empty() && line.len() + 1 + word.len() > 78 {
                self.text_line(&line);
                line.clear();
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        if !line.is_empty() {
            self.text_line(&line);
        }
    }

    /// One escaped line of text, which must not read as a request.
    fn text_line(&mut self, line: &str) {
        if line.starts_with('.') {
            self.out.push_str("\\&");
        }
        self.out.push_str(line);
        self.out.push('\n');
    }

    fn paragraph(&mut self, text: &str) {
        self.paragraph_break();
        self.filled(text);
    }

    /// Lines kept as written (examples, tables), less their 4-space indent.
    fn verbatim(&mut self, lines: &[&str]) {
        self.paragraph_break();
        self.out.push_str(".nf\n");
        for line in lines {
            let line = line.get(4.min(indent(line))..).unwrap_or(line);
            self.text_line(&esc(line));
        }
        self.out.push_str(".fi\n");
    }

    /// An option: its term, then its description indented below.
    fn entry(&mut self, name: &str, description: &str) {
        self.out.push_str(".TP\n");
        self.text_line(&term(name));
        self.filled(description);
        self.heading = false;
    }
}

/// Render the sections of a help text (after its first line) as `.SH` or
/// `.SS` (`level`) sections. With `.SH`, `USAGE` becomes SYNOPSIS and
/// DESCRIPTION.
fn sections(help: &str, level: &str, roff: &mut Roff) {
    let lines: Vec<&str> = help.lines().collect();
    let mut i = 0;
    let mut usage = false;
    let mut runs_in_section = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        if line.trim().is_empty() {
            continue;
        }
        if indent(line) == 0 {
            // A paragraph at the margin: a section header, or a labelled
            // note ("Exit codes: …").
            let mut text = line.to_string();
            let header = is_header(line);
            while let Some(&next) = lines.get(i) {
                let done = if header {
                    text.ends_with(':')
                } else {
                    next.trim().is_empty() || labelled(next).is_some()
                };
                if done || indent(next) > 0 {
                    break;
                }
                join(&mut text, next);
                i += 1;
            }
            runs_in_section = 0;
            if header {
                let text = text.trim_end_matches(':');
                let (title, note) = match text.split_once(" (") {
                    Some((title, note)) => (title, Some(note.trim_end_matches(')'))),
                    None => (text, None),
                };
                usage = title == "USAGE" && level == "SH";
                roff.heading(level, if usage { "SYNOPSIS" } else { title });
                if let Some(note) = note {
                    roff.paragraph(&format!("{}.", capitalised(note)));
                }
            } else {
                usage = false;
                match labelled(&text) {
                    Some((label, rest)) => {
                        roff.heading(level, &label.to_ascii_uppercase());
                        roff.paragraph(&capitalised(rest));
                    }
                    None => roff.paragraph(&text),
                }
            }
            continue;
        }
        if is_entry(line) {
            let (name, first) = split_entry(line);
            let mut description = first.to_string();
            while let Some(&next) = lines.get(i) {
                if next.trim().is_empty() || indent(next) <= 8 {
                    break;
                }
                join(&mut description, next.trim());
                i += 1;
            }
            roff.entry(name, &description);
            continue;
        }
        // A run of indented lines up to the next blank line or entry.
        let start = i - 1;
        while let Some(&next) = lines.get(i) {
            if next.trim().is_empty() || is_entry(next) || indent(next) == 0 {
                break;
            }
            i += 1;
        }
        let run = lines.get(start..i).unwrap_or(&[]);
        runs_in_section += 1;
        if usage && runs_in_section == 2 {
            roff.heading(level, "DESCRIPTION");
        }
        if is_prose(run) {
            let text: Vec<&str> = run.iter().map(|line| line.trim()).collect();
            roff.paragraph(&text.join(" "));
        } else {
            roff.verbatim(run);
        }
    }
}

/// `"domq lint — check HTML …"` → `"check HTML …"`.
fn tagline(help: &str) -> &str {
    let first = help.lines().next().unwrap_or("");
    first
        .split_once(" — ")
        .map_or(first, |(_, tagline)| tagline)
}

/// The text after a help text's first line.
fn body(help: &str) -> &str {
    help.split_once('\n').map_or("", |(_, body)| body)
}

/// The man page, `domq(1)`, as roff.
pub fn render() -> String {
    let mut roff = Roff {
        out: format!(
            ".\\\" The domq(1) man page, printed by `domq man` from `domq --help`.\n\
             .TH DOMQ 1 \"\" \"domq {}\" \"User Commands\"\n",
            env!("CARGO_PKG_VERSION"),
        ),
        heading: false,
    };
    roff.heading("SH", "NAME");
    roff.paragraph(&format!("domq - {}", tagline(args::HELP)));
    sections(body(args::HELP), "SH", &mut roff);
    let subcommands = args::FILE_SUBCOMMANDS
        .iter()
        .map(|&(name, help, _)| (name, help))
        .chain([("mcp", args::MCP_HELP), ("serve", args::SERVE_HELP)]);
    for (name, help) in subcommands {
        roff.heading("SH", &format!("DOMQ {}", name.to_ascii_uppercase()));
        roff.paragraph(&format!("{}.", capitalised(tagline(help))));
        sections(body(help), "SS", &mut roff);
    }
    roff.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_entries() {
        let help = "OPTIONS:\n    -a, --attribute <NAME>      Print this\n                                attribute.\n        --markdown-links <STYLE>\n                                Link style: inline\n\n    -h, --help                  Help\nmore\n";
        assert_eq!(
            entries(help),
            [
                Entry {
                    term: "-a, --attribute <NAME>".into(),
                    description: "Print this attribute.".into()
                },
                Entry {
                    term: "--markdown-links <STYLE>".into(),
                    description: "Link style: inline".into()
                },
                Entry {
                    term: "-h, --help".into(),
                    description: "Help".into()
                },
            ]
        );
    }

    #[test]
    fn every_option_has_a_summary() {
        let subcommands = args::FILE_SUBCOMMANDS
            .iter()
            .map(|&(_, help, options)| (help, options.iter().collect::<Vec<_>>()));
        for (help, options) in [
            (args::HELP, args::main_options().collect::<Vec<_>>()),
            (args::MCP_HELP, args::MCP_OPTIONS.iter().collect()),
            (args::SERVE_HELP, args::SERVE_OPTIONS.iter().collect()),
        ]
        .into_iter()
        .chain(subcommands)
        {
            for opt in options {
                let summary = summary(help, opt).unwrap_or_default();
                assert!(summary.len() > 3, "--{}: {summary:?}", opt.long);
                assert!(!summary.ends_with([' ', ',', ':', '.']), "{summary:?}");
            }
        }
        let summary = |long| {
            let opt = args::main_options()
                .find(|o| o.long == long)
                .expect("option");
            summary(args::HELP, opt).expect("summary")
        };
        assert_eq!(summary("attribute"), "Print this attribute of each match");
        assert_eq!(summary("markdown-links"), "Link style for -m/--markdown");
        assert_eq!(
            summary("markdown-drop-data-uris"),
            "Strip data: URIs in Markdown links and images"
        );
        assert_eq!(summary("encoding"), "Decode the input as LABEL");
        assert_eq!(
            summary("base"),
            "Resolve relative href/src/... URLs against URL"
        );
        let format = &args::LINT_OPTIONS[0];
        assert_eq!(
            super::summary(args::LINT_HELP, format).as_deref(),
            Some("Output format")
        );
    }

    #[test]
    fn roff_escapes() {
        assert_eq!(esc("--a 'b' \\ é"), "\\-\\-a \\(aqb\\(aq \\e \\[u00E9]");
        assert_eq!(esc(".TH"), "\\&.TH");
        assert_eq!(
            term("-a, --attribute <NAME>"),
            "\\fB\\-a\\fR, \\fB\\-\\-attribute\\fR \\fI<NAME>\\fR"
        );
    }

    #[test]
    fn man_page_covers_the_help() {
        let page = render();
        assert!(page.starts_with(".\\\" The domq(1) man page"));
        for section in [
            ".SH \"NAME\"\ndomq \\- query HTML with CSS selectors\n",
            ".SH \"SYNOPSIS\"\n",
            ".SH \"DESCRIPTION\"\nReads HTML from stdin",
            ".SH \"EXAMPLES\"\n",
            ".SH \"OUTPUT\"\nDefault: matching elements as HTML",
            ".SH \"SELECTORS\"\n",
            ".SH \"EXIT CODES\"\n",
            ".SH \"DOMQ LINT\"\nCheck HTML for common accessibility and markup problems.\n",
            ".SS \"RULES\"\n",
            ".SH \"DOMQ DIFF\"\nCompare two HTML documents by their structure.\n",
            ".SH \"DOMQ LLMS\\-TXT\"\nWrite llms.txt and llms\\-full.txt for a built static site.\n",
            ".SH \"DOMQ MCP\"\n",
            ".TP\n\\fB\\-a\\fR, \\fB\\-\\-attribute\\fR \\fI<NAME>\\fR\nPrint this attribute of each match (skips matches without it). With no\nselector, searches all elements.\n",
        ] {
            assert!(page.contains(section), "{section:?} not in\n{page}");
        }
        let subcommand_options = args::FILE_SUBCOMMANDS
            .iter()
            .flat_map(|(_, _, options)| options.iter());
        for opt in args::main_options()
            .chain(subcommand_options)
            .chain(args::MCP_OPTIONS)
            .chain(args::SERVE_OPTIONS)
        {
            let long = format!("\\fB\\-\\-{}\\fR", esc(opt.long));
            assert!(page.contains(&long), "{long}");
        }
        // Every line is text or a request; none starts with a stray quote.
        assert!(page.lines().all(|l| !l.starts_with('\'')));
        // Filled text is wrapped (verbatim lines are as long as in the
        // help), and no section opens with an empty paragraph.
        assert!(page.lines().all(|l| l.len() <= 100), "{page}");
        assert!(!page.contains("\"\n.PP\n"), "{page}");
    }
}
