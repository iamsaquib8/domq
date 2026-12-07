//! Hints for selectors written in another tool's dialect — jQuery's
//! positional filters, Scrapy's `::text` and `::attr()`, XPath — shown under
//! the caret of a selector error. The library's error says what is wrong;
//! the hint says what to write instead.

/// What a selector is for, which decides what a hint can suggest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// The SELECTOR argument, where output flags such as `-t` apply.
    Query,
    /// The selector of an `-e NAME=SPEC` field.
    Field,
    /// A `-r` selector: only which elements it matches counts.
    Remove,
}

/// The hint for a selector error at byte `at` of `selector`, if what is
/// there looks like another tool's syntax.
pub fn hint(selector: &str, at: usize, usage: Use) -> Option<String> {
    let here = selector.get(at..)?;
    if here.starts_with('/') || selector.trim_start().starts_with("(/") {
        return Some(
            "this looks like XPath, which domq does not read: write a CSS selector \
             (//div[@class='x']//a is div[class='x'] a, or div.x a)"
                .into(),
        );
    }
    if here.starts_with('@') {
        return Some("XPath's [@name] is [name] in CSS (div[@id='x'] is div[id='x'])".into());
    }
    let (element, rest) = match here.strip_prefix("::") {
        Some(rest) => (true, rest),
        None => (false, here.strip_prefix(':')?),
    };
    let len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(rest.len());
    let name = rest.get(..len)?.to_ascii_lowercase();
    let arg = rest
        .get(len..)
        .and_then(|r| r.strip_prefix('('))
        .and_then(|r| r.split_once(')'))
        .map(|(arg, _)| arg.trim());
    let written = match arg {
        Some(arg) => format!("{}{name}({arg})", if element { "::" } else { ":" }),
        None => format!("{}{name}", if element { "::" } else { ":" }),
    };
    if element {
        let before = selector.get(..at).unwrap_or("").trim_end();
        return scrapy(&name, arg, before, usage)
            .map(|fix| format!("'{written}' is Scrapy (parsel), not CSS: {fix}"));
    }
    jquery(&name, arg, usage).map(|fix| format!("'{written}' is jQuery, not CSS: {fix}"))
}

/// What to write instead of Scrapy's `::text` / `::attr(NAME)`, which
/// followed `before`.
fn scrapy(name: &str, arg: Option<&str>, before: &str, usage: Use) -> Option<String> {
    Some(match (name, arg, usage) {
        ("text", None, Use::Query) => "drop it and add -t (--text) for the text".into(),
        ("text", None, Use::Field) => "drop it: a field's value is the text of its match".into(),
        ("attr", Some(attr), Use::Query) => {
            format!("drop it and add -a {attr} (--attribute {attr})")
        }
        ("attr", Some(attr), Use::Field) => {
            let attr = attr
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| attr.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(attr);
            format!("write {before}@{attr}")
        }
        ("text", None, Use::Remove) | ("attr", Some(_), Use::Remove) => "drop it".into(),
        _ => return None,
    })
}

/// What to write instead of a jQuery extension, `:name(arg)`.
fn jquery(name: &str, arg: Option<&str>, usage: Use) -> Option<String> {
    // jQuery's positional filters count from 0; :nth-of-type() from 1.
    let index = |arg: Option<&str>| arg.and_then(|a| a.parse::<u64>().ok());
    Some(match (name, arg) {
        ("first", None) => match usage {
            Use::Query => "use :first-of-type (or :first-child), or -1 for the first match".into(),
            Use::Field => {
                "without [] a field already takes the first match (drop it), or use :first-of-type"
                    .into()
            }
            Use::Remove => "use :first-of-type (or :first-child)".into(),
        },
        ("last", None) => "use :last-of-type (or :last-child)".into(),
        ("eq", Some(_)) => match index(arg) {
            Some(n) => format!(
                "it counts from 0 over the matched set; :nth-of-type({0}) (or :nth-child({0})) counts sibling position instead",
                n.saturating_add(1)
            ),
            None => "it indexes the matched set; :nth-of-type(N) (or :nth-child(N)) count sibling position from 1".into(),
        },
        ("gt", Some(_)) => match index(arg) {
            Some(n) => format!(
                "it counts from 0 over the matched set; :nth-of-type(n+{}) counts sibling position instead",
                n.saturating_add(2)
            ),
            None => "it indexes the matched set; :nth-of-type(n+N) counts sibling position from 1".into(),
        },
        ("lt", Some(_)) => match index(arg) {
            Some(n) => format!(
                "it counts from 0 over the matched set; :nth-of-type(-n+{n}) counts sibling position instead"
            ),
            None => "it indexes the matched set; :nth-of-type(-n+N) counts sibling position from 1".into(),
        },
        ("even", None) => {
            "it counts from 0 over the matched set; :nth-of-type(odd) counts sibling position instead".into()
        }
        ("odd", None) => {
            "it counts from 0 over the matched set; :nth-of-type(even) counts sibling position instead".into()
        }
        ("visible" | "hidden", None) => {
            let markup = if name == "visible" {
                ":not([hidden])"
            } else {
                "[hidden] or [type=hidden]"
            };
            let remove = match usage {
                Use::Remove => "",
                _ => ", or drop hidden elements first with -r '[hidden]'",
            };
            format!(
                "it needs CSS and layout, which domq does not compute; match the markup \
                 instead, such as {markup}{remove}"
            )
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hint for `selector`, failing where `domq` says it does.
    fn hint_for(selector: &str, usage: Use) -> Option<String> {
        let at = domq::Selector::parse(selector)
            .expect_err("invalid")
            .position();
        hint(selector, at, usage)
    }

    #[test]
    fn jquery_habits() {
        for (selector, expected) in [
            (
                "li:first",
                "':first' is jQuery, not CSS: use :first-of-type (or :first-child), or -1 for the first match",
            ),
            (
                "ul > li:last span",
                "':last' is jQuery, not CSS: use :last-of-type (or :last-child)",
            ),
            (
                "tr:eq(2)",
                "':eq(2)' is jQuery, not CSS: it counts from 0 over the matched set; :nth-of-type(3) (or :nth-child(3)) counts sibling position instead",
            ),
            (
                "tr:EQ( 0 )",
                "':eq(0)' is jQuery, not CSS: it counts from 0 over the matched set; :nth-of-type(1) (or :nth-child(1)) counts sibling position instead",
            ),
            (
                "tr:eq(x)",
                "':eq(x)' is jQuery, not CSS: it indexes the matched set; :nth-of-type(N) (or :nth-child(N)) count sibling position from 1",
            ),
            (
                "tr:gt(1)",
                "':gt(1)' is jQuery, not CSS: it counts from 0 over the matched set; :nth-of-type(n+3) counts sibling position instead",
            ),
            (
                "tr:lt(2)",
                "':lt(2)' is jQuery, not CSS: it counts from 0 over the matched set; :nth-of-type(-n+2) counts sibling position instead",
            ),
            (
                "tr:even",
                "':even' is jQuery, not CSS: it counts from 0 over the matched set; :nth-of-type(odd) counts sibling position instead",
            ),
            (
                "a:not(:first)",
                "':first' is jQuery, not CSS: use :first-of-type (or :first-child), or -1 for the first match",
            ),
            (
                "div:visible",
                "':visible' is jQuery, not CSS: it needs CSS and layout, which domq does not \
                 compute; match the markup instead, such as :not([hidden]), or drop hidden \
                 elements first with -r '[hidden]'",
            ),
            (
                "input:hidden",
                "':hidden' is jQuery, not CSS: it needs CSS and layout, which domq does not \
                 compute; match the markup instead, such as [hidden] or [type=hidden], or drop \
                 hidden elements first with -r '[hidden]'",
            ),
        ] {
            assert_eq!(
                hint_for(selector, Use::Query).as_deref(),
                Some(expected),
                "{selector}"
            );
        }
        assert_eq!(
            hint_for("li:first", Use::Field).as_deref(),
            Some(
                "':first' is jQuery, not CSS: without [] a field already takes the first match (drop it), or use :first-of-type"
            )
        );
    }

    #[test]
    fn scrapy_habits() {
        for (selector, usage, expected) in [
            (
                "h1::text",
                Use::Query,
                "'::text' is Scrapy (parsel), not CSS: drop it and add -t (--text) for the text",
            ),
            (
                "h1 ::text",
                Use::Field,
                "'::text' is Scrapy (parsel), not CSS: drop it: a field's value is the text of its match",
            ),
            (
                "a::attr(href)",
                Use::Query,
                "'::attr(href)' is Scrapy (parsel), not CSS: drop it and add -a href (--attribute href)",
            ),
            (
                "a.next::attr(href)",
                Use::Field,
                "'::attr(href)' is Scrapy (parsel), not CSS: write a.next@href",
            ),
            (
                "a::attr(\"href\")",
                Use::Field,
                "'::attr(\"href\")' is Scrapy (parsel), not CSS: write a@href",
            ),
            (
                "nav::text",
                Use::Remove,
                "'::text' is Scrapy (parsel), not CSS: drop it",
            ),
        ] {
            assert_eq!(
                hint_for(selector, usage).as_deref(),
                Some(expected),
                "{selector}"
            );
        }
    }

    #[test]
    fn xpath_habits() {
        let xpath = "this looks like XPath, which domq does not read: write a CSS selector \
                     (//div[@class='x']//a is div[class='x'] a, or div.x a)";
        for selector in [
            "//div[@class='x']",
            "/html/body",
            ".//a",
            "(//a)[1]",
            "a/@href",
        ] {
            assert_eq!(
                hint_for(selector, Use::Query).as_deref(),
                Some(xpath),
                "{selector}"
            );
        }
        assert_eq!(
            hint_for("div[@id='x']", Use::Query).as_deref(),
            Some("XPath's [@name] is [name] in CSS (div[@id='x'] is div[id='x'])")
        );
    }

    #[test]
    fn no_hint_for_other_errors() {
        for selector in [
            "a:hover",
            "li::before",
            "p::first-line",
            "div >> p",
            "[",
            "a,",
        ] {
            assert_eq!(hint_for(selector, Use::Query), None, "{selector}");
        }
        // Positions out of range or inside a character are no hint, not a panic.
        assert_eq!(hint("é:first", 1, Use::Query), None);
        assert_eq!(hint("a", 9, Use::Query), None);
    }
}
