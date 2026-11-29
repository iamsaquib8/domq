//! HTML forms as data ([`Dom::forms`]): where each form submits, with which
//! method and encoding, and the fields and submit buttons it has — what an
//! agent needs to fill one in through an HTTP client or a browser.
//!
//! Two walks over the document, whatever its shape: one finds the forms,
//! the ids and the `<label for>`s, the other the controls, their owners,
//! labels and options. Names are cut like the outline's.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::collapse;
use super::outline::{MAX_NAME_LEN, head_text, truncate_name};
use crate::node::NodeKind;
use crate::serialize::{is_space, walk};
use crate::tags::{self, Display};
use crate::tree::{Dom, NodeRef};
use crate::url::{normalize, resolve_url};

/// A `<form>` found by [`Dom::forms`]: where and how it submits, and the
/// controls it submits.
///
/// ```
/// let dom = domq::parse(r#"<form action="search" method="get">
///   <input type="search" name="q" placeholder="Search the docs">
/// </form>"#);
/// let form = &dom.forms(Some("https://example.com/docs/"))[0];
/// assert_eq!((form.action.as_str(), form.method), ("https://example.com/docs/search", "get"));
/// assert_eq!(form.enctype, "application/x-www-form-urlencoded");
/// assert_eq!(form.fields[0].label.as_deref(), Some("Search the docs"));
/// assert!(form.submit_buttons.is_empty());
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Form<'a> {
    /// The `<form>` element (its `id`, `name` and any other attribute are
    /// there).
    pub node: NodeRef<'a>,
    /// Where the form submits: its `action` resolved against the base URL
    /// (see [`Dom::base_url`]). A form without an `action` (or with an empty
    /// one) submits to the page itself: the `base` given to [`Dom::forms`],
    /// cleaned up, or `""` when none was given.
    pub action: String,
    /// `"get"`, `"post"` or `"dialog"`: the `method` attribute, ASCII
    /// case-insensitively; `"get"` when it is missing or not one of those,
    /// as in a browser.
    pub method: &'static str,
    /// How the fields are encoded: `"application/x-www-form-urlencoded"`
    /// (the default, also for an unknown `enctype`), `"multipart/form-data"`
    /// or `"text/plain"`.
    pub enctype: &'static str,
    /// The form's fields in document order: its `<input>`s (other than
    /// buttons), `<select>`s and `<textarea>`s, including those outside the
    /// `<form>` element that name it in their `form` attribute, and hidden
    /// inputs (a CSRF token is one).
    pub fields: Vec<FormField<'a>>,
    /// The buttons that submit the form, in document order: `<button>`
    /// (whose default type is `submit`), `<input type=submit>` and `<input
    /// type=image>`. Reset and plain buttons are left out.
    pub submit_buttons: Vec<SubmitButton<'a>>,
}

/// One field of a [`Form`]: an `<input>`, `<select>` or `<textarea>`.
///
/// ```
/// let dom = domq::parse(r#"<form>
///   <label>Size <select name="size"><option>S<option selected>M<option>L</select></label>
///   <textarea name="note" readonly>Leave at the door</textarea>
/// </form>"#);
/// let form = &dom.forms(None)[0];
/// let size = &form.fields[0];
/// assert_eq!((size.kind, size.label.as_deref(), size.value.as_str()), ("select-one", Some("Size"), "M"));
/// assert_eq!(size.options.len(), 3);
/// let note = &form.fields[1];
/// assert_eq!((note.kind, note.value.as_str(), note.readonly), ("textarea", "Leave at the door", true));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct FormField<'a> {
    /// The `<input>`, `<select>` or `<textarea>` element.
    pub node: NodeRef<'a>,
    /// The `name` attribute as written: the key the value is submitted
    /// under. `None` when it is missing (the field is not submitted).
    pub name: Option<&'a str>,
    /// The control's type, as the DOM's `type` property gives it: an
    /// `<input>`'s `type` attribute lowercased (`"text"`, `"email"`,
    /// `"password"`, `"checkbox"`, `"radio"`, `"hidden"`, `"file"`, …;
    /// `"text"` when missing or unknown), `"select-one"`,
    /// `"select-multiple"` or `"textarea"`.
    pub kind: &'static str,
    /// What the field is called on screen, on one line: from
    /// `aria-labelledby`, `aria-label`, a `<label for>` naming its `id`, a
    /// `<label>` around it, `placeholder` or `title`, in that order (the
    /// order [`Dom::outline`] names controls in, without the value). A
    /// `<select>` or `<textarea>` inside the label is not part of it. Cut
    /// to 100 characters, ending in `…`. `None` when there is none, and
    /// always for hidden inputs.
    pub label: Option<String>,
    /// The current value, as a browser would submit it: the `value`
    /// attribute as written (`"on"` for a checkbox or radio without one,
    /// `""` for a file input), a `<textarea>`'s text, or the value of a
    /// `<select>`'s first selected option (`""` if none is).
    pub value: String,
    /// Whether a checkbox or radio button is checked (its `checked`
    /// attribute; of several checked radio buttons with one name in a form,
    /// the last). `false` for every other kind.
    pub checked: bool,
    /// The `required` attribute is present.
    pub required: bool,
    /// The field is disabled, by its own `disabled` attribute or a
    /// `<fieldset disabled>` around it (outside that fieldset's first
    /// `<legend>`). A browser does not submit it.
    pub disabled: bool,
    /// The `readonly` attribute is present (on an `<input>` or
    /// `<textarea>`).
    pub readonly: bool,
    /// A `<select>`'s options in document order (those in `<optgroup>`s
    /// included), with which are selected as a browser shows the page:
    /// without a `selected` attribute, a single-choice list selects its first
    /// enabled option, and with several, only the last. Empty for other
    /// kinds.
    pub options: Vec<SelectOption>,
}

/// One `<option>` of a `<select>` [`FormField`].
///
/// ```
/// let dom = domq::parse(r#"<form><select name="c">
///   <option value="">Choose…</option>
///   <optgroup label="Europe" disabled><option value="fr">France</option></optgroup>
/// </select></form>"#);
/// let options = &dom.forms(None)[0].fields[0].options;
/// assert_eq!((options[0].value.as_str(), options[0].label.as_str()), ("", "Choose…"));
/// assert!(options[0].selected);
/// assert_eq!((options[1].value.as_str(), options[1].disabled), ("fr", true));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    /// The submitted value: the `value` attribute as written, or else the
    /// option's text with whitespace collapsed.
    pub value: String,
    /// What the list shows: the `label` attribute, or else the option's
    /// text, with whitespace collapsed.
    pub label: String,
    /// Whether the option is selected (see [`FormField::options`]).
    pub selected: bool,
    /// The option, or an `<optgroup>` around it, has `disabled`.
    pub disabled: bool,
}

/// A button that submits a [`Form`]: a `<button>` of type `submit`, an
/// `<input type=submit>` or an `<input type=image>`.
///
/// ```
/// let dom = domq::parse(r#"<form action="/save" method="post">
///   <button name="op" value="draft" formaction="/draft">Save draft</button>
///   <input type="submit" value="Publish">
/// </form>"#);
/// let buttons = &dom.forms(Some("https://example.com/"))[0].submit_buttons;
/// assert_eq!(buttons[0].label, "Save draft");
/// assert_eq!((buttons[0].name, buttons[0].value), (Some("op"), Some("draft")));
/// assert_eq!(buttons[0].action.as_deref(), Some("https://example.com/draft"));
/// assert_eq!((buttons[1].label.as_str(), buttons[1].action.as_deref()), ("Publish", None));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct SubmitButton<'a> {
    /// The `<button>` or `<input>` element.
    pub node: NodeRef<'a>,
    /// The `name` attribute as written: submitting with this button adds
    /// `name=value` (for an image button, the click position as `name.x`
    /// and `name.y`).
    pub name: Option<&'a str>,
    /// The `value` attribute as written.
    pub value: Option<&'a str>,
    /// What the button says, on one line: `aria-label`, then a `<button>`'s
    /// text, an image button's `alt`, `title` or `value`; `"Submit"` for an
    /// input without any (as a browser shows it). Cut like
    /// [`FormField::label`].
    pub label: String,
    /// Where submitting with this button goes instead of [`Form::action`]:
    /// its `formaction`, resolved the same way. `None` without one.
    pub action: Option<String>,
    /// The method it submits with instead of [`Form::method`]: its
    /// `formmethod` (`"get"` for an unknown one). `None` without one.
    pub method: Option<&'static str>,
    /// The button is disabled, as for [`FormField::disabled`].
    pub disabled: bool,
}

impl Dom {
    /// Every `<form>` in the document, in document order: where it submits
    /// (resolved against `base` and the page's `<base href>`, as
    /// [`Dom::links`] resolves links), with which method and encoding, its
    /// fields with their names, types, labels and current values, and its
    /// submit buttons. What an agent that fills forms elsewhere (an HTTP
    /// client, a browser) needs, without guessing from the HTML.
    ///
    /// A control belongs to the form named by its `form` attribute (when the
    /// first element with that id is a form; otherwise to none), or else to
    /// the innermost `<form>` around it. Controls that belong to no form are
    /// not listed; [`Dom::outline`] has every control of the page. Hidden
    /// content is not skipped (a browser submits hidden fields too), but
    /// `<template>` content is not part of the document, and `<svg>` and
    /// `<math>` hold no HTML forms.
    ///
    /// ```
    /// let dom = domq::parse(r#"
    ///   <form action="/login" method="POST">
    ///     <label for="email">Email</label> <input id="email" type="email" name="email" required>
    ///     <label>Password <input type="password" name="password"></label>
    ///     <label><input type="checkbox" name="remember" checked> Remember me</label>
    ///     <input type="hidden" name="csrf" value="t0k3n">
    ///     <button>Sign in</button>
    ///   </form>"#);
    /// let forms = dom.forms(Some("https://example.com/account/"));
    /// let form = &forms[0];
    /// assert_eq!((form.action.as_str(), form.method), ("https://example.com/login", "post"));
    /// let fields: Vec<_> = form
    ///     .fields
    ///     .iter()
    ///     .map(|f| (f.name.unwrap_or(""), f.kind, f.label.as_deref(), f.value.as_str()))
    ///     .collect();
    /// assert_eq!(fields, [
    ///     ("email", "email", Some("Email"), ""),
    ///     ("password", "password", Some("Password"), ""),
    ///     ("remember", "checkbox", Some("Remember me"), "on"),
    ///     ("csrf", "hidden", None, "t0k3n"),
    /// ]);
    /// assert!(form.fields[0].required && form.fields[2].checked);
    /// assert_eq!(form.submit_buttons[0].label, "Sign in");
    /// ```
    pub fn forms(&self, base: Option<&str>) -> Vec<Form<'_>> {
        let base_url = self.base_url(base);
        let urls = Urls {
            base: base_url.as_deref().unwrap_or(""),
            page: base.map(normalize).unwrap_or_default(),
        };
        collect(self, &urls)
    }
}

/// What form URLs resolve against.
struct Urls<'u> {
    /// [`Dom::base_url`], or `""`.
    base: &'u str,
    /// The page's own URL, where a form without an action submits.
    page: String,
}

impl Urls<'_> {
    fn action(&self, value: &str) -> String {
        if value.trim_matches(is_space).is_empty() {
            self.page.clone()
        } else {
            resolve_url(self.base, value)
        }
    }
}

/// The `<input>` types a browser knows; any other is `"text"`.
const INPUT_TYPES: &[&str] = &[
    "hidden",
    "text",
    "search",
    "tel",
    "url",
    "email",
    "password",
    "date",
    "month",
    "week",
    "time",
    "datetime-local",
    "number",
    "range",
    "color",
    "checkbox",
    "radio",
    "file",
    "submit",
    "image",
    "reset",
    "button",
];

/// An `<input>`'s type (see [`FormField::kind`]).
fn input_type(node: NodeRef<'_>) -> &'static str {
    let Some(ty) = node.attr("type") else {
        return "text";
    };
    INPUT_TYPES
        .iter()
        .find(|t| t.eq_ignore_ascii_case(ty))
        .copied()
        .unwrap_or("text")
}

/// A `method` or `formmethod` value; `"get"` for an unknown one.
fn method(value: &str) -> &'static str {
    ["post", "dialog"]
        .into_iter()
        .find(|m| m.eq_ignore_ascii_case(value.trim_matches(is_space)))
        .unwrap_or("get")
}

/// An `enctype` value; the URL encoding for an unknown one.
fn enctype(value: Option<&str>) -> &'static str {
    let value = value.unwrap_or("").trim_matches(is_space);
    ["multipart/form-data", "text/plain"]
        .into_iter()
        .find(|e| e.eq_ignore_ascii_case(value))
        .unwrap_or("application/x-www-form-urlencoded")
}

/// Content that holds no forms of the document: a template's (not part of
/// it), SVG's and MathML's (not HTML).
fn no_forms_inside(tag: &str) -> bool {
    matches!(tag, "template" | "svg" | "math")
}

/// Elements whose text is not part of a label around them: other controls
/// (a `<select>`'s options, a `<textarea>`'s value, a button) and content
/// that is not shown.
fn hides_label_text(node: NodeRef<'_>, tag: &str) -> bool {
    matches!(tag, "select" | "textarea" | "button" | "datalist")
        || tags::display(tag) == Display::Hidden
        || node.hides_itself()
}

/// Readable text for a name, on one line, kept to one character more than
/// the longest name (so cutting it to a name gives what the whole text would).
#[derive(Default)]
struct NameText {
    text: String,
    chars: usize,
    space: bool,
}

impl NameText {
    fn push(&mut self, text: &str) {
        for (i, word) in text.split(is_space).enumerate() {
            if i > 0 {
                self.space = true;
            }
            if word.is_empty() {
                continue;
            }
            if self.chars > MAX_NAME_LEN {
                return;
            }
            if self.space && !self.text.is_empty() {
                self.text.push(' ');
                self.chars += 1;
            }
            self.space = false;
            for c in word
                .chars()
                .take(MAX_NAME_LEN + 1 - self.chars.min(MAX_NAME_LEN))
            {
                self.text.push(c);
                self.chars += 1;
            }
        }
    }
}

/// A control whose name is worked out after the walk, once the labels'
/// text is complete: `(form, index, wrapping label)`.
type Pending<'a> = (usize, usize, Option<NodeRef<'a>>);

/// The second walk's state.
struct Collector<'a> {
    forms: Vec<Form<'a>>,
    /// Form index by the `<form>` element's arena index.
    form_index: BTreeMap<usize, usize>,
    /// The first element with each id.
    ids: BTreeMap<&'a str, NodeRef<'a>>,
    /// Open `<form>`s, innermost last.
    open_forms: Vec<usize>,
    /// Open `<label>`s, innermost last: the element, its text so far, and
    /// whether it already labels a control.
    open_labels: Vec<(NodeRef<'a>, NameText, bool)>,
    /// Each `<label>`'s finished text, by arena index (empty ones left out).
    label_texts: BTreeMap<usize, String>,
    /// Open elements whose text is no label's.
    no_label_text: usize,
    /// Open `<fieldset disabled>`s, minus those whose first `<legend>` is
    /// open.
    disabled: usize,
    /// Open disabled `<optgroup>`s.
    disabled_groups: usize,
    /// Open `<select>`s: the field their options go to, if it is in a form.
    selects: Vec<Option<(usize, usize)>>,
    fields: Vec<Pending<'a>>,
    buttons: Vec<(usize, usize)>,
}

fn collect<'a>(dom: &'a Dom, urls: &Urls<'_>) -> Vec<Form<'a>> {
    // Pass 1: the forms (so a control can name one further down), the first
    // element with each id, and the labels with `for`.
    let mut forms: Vec<Form<'a>> = Vec::new();
    let mut form_index = BTreeMap::new();
    let mut ids: BTreeMap<&'a str, NodeRef<'a>> = BTreeMap::new();
    let mut labels_for: BTreeMap<&'a str, Vec<NodeRef<'a>>> = BTreeMap::new();
    for root in dom.roots() {
        walk(root, |node, enter| {
            let Some(tag) = node.tag_name() else {
                return false;
            };
            if !enter || no_forms_inside(tag) {
                return false;
            }
            if let Some(id) = node.attr("id") {
                ids.entry(id).or_insert(node);
            }
            if tag == "form" {
                form_index.insert(node.id().index(), forms.len());
                forms.push(Form {
                    node,
                    action: urls.action(node.attr("action").unwrap_or("")),
                    method: method(node.attr("method").unwrap_or("")),
                    enctype: enctype(node.attr("enctype")),
                    fields: Vec::new(),
                    submit_buttons: Vec::new(),
                });
            } else if tag == "label"
                && let Some(target) = node.attr("for")
            {
                labels_for.entry(target).or_default().push(node);
            }
            true
        });
    }
    if forms.is_empty() {
        return forms;
    }

    // Pass 2: the controls.
    let mut c = Collector {
        forms,
        form_index,
        ids,
        open_forms: Vec::new(),
        open_labels: Vec::new(),
        label_texts: BTreeMap::new(),
        no_label_text: 0,
        disabled: 0,
        disabled_groups: 0,
        selects: Vec::new(),
        fields: Vec::new(),
        buttons: Vec::new(),
    };
    for root in dom.roots() {
        walk(root, |node, enter| c.visit(node, enter, urls));
    }

    // Names, now that every label's text is known.
    for &(form, index, wrap) in &c.fields {
        let label = c
            .forms
            .get(form)
            .and_then(|f| f.fields.get(index))
            .and_then(|field| field_label(field, wrap, &c.ids, &labels_for, &c.label_texts));
        if let Some(field) = c.forms.get_mut(form).and_then(|f| f.fields.get_mut(index)) {
            field.label = label;
        }
    }
    for &(form, index) in &c.buttons {
        if let Some(button) = c
            .forms
            .get_mut(form)
            .and_then(|f| f.submit_buttons.get_mut(index))
        {
            button.label = button_label(button.node);
        }
    }
    for form in &mut c.forms {
        for field in &mut form.fields {
            if field.kind.starts_with("select") {
                finish_select(field);
            }
        }
        uncheck_radio_groups(&mut form.fields);
    }
    c.forms
}

impl<'a> Collector<'a> {
    /// Visit a node during `walk`; returns whether to descend.
    fn visit(&mut self, node: NodeRef<'a>, enter: bool, urls: &Urls<'_>) -> bool {
        let tag = match node.kind() {
            NodeKind::Element { tag } => tag,
            NodeKind::Text(text) => {
                if self.no_label_text == 0
                    && let Some((_, label, _)) = self.open_labels.last_mut()
                {
                    label.push(text);
                }
                return false;
            }
            NodeKind::Comment(_) | NodeKind::Doctype(_) => return false,
        };
        if enter {
            if no_forms_inside(tag) {
                return false;
            }
            if tag == "option"
                && let Some(&slot) = self.selects.last()
            {
                self.option(node, slot);
                return false;
            }
            self.enter(node, tag, urls);
            true
        } else {
            self.exit(node, tag);
            false
        }
    }

    fn enter(&mut self, node: NodeRef<'a>, tag: &str, urls: &Urls<'_>) {
        if tags::display(tag) != Display::Inline || tag == "br" {
            self.label_space();
        }
        match tag {
            "form" => {
                if let Some(&index) = self.form_index.get(&node.id().index()) {
                    self.open_forms.push(index);
                }
            }
            "label" => self.open_labels.push((node, NameText::default(), false)),
            "fieldset" if node.has_attr("disabled") => self.disabled += 1,
            "legend" if first_legend_of_disabled(node) => {
                self.disabled = self.disabled.saturating_sub(1);
            }
            "optgroup" if node.has_attr("disabled") => self.disabled_groups += 1,
            "input" | "select" | "textarea" | "button" => self.control(node, tag, urls),
            _ => {}
        }
        if hides_label_text(node, tag) {
            self.no_label_text += 1;
        }
    }

    /// Undo what [`Collector::enter`] did for this element.
    fn exit(&mut self, node: NodeRef<'a>, tag: &str) {
        if hides_label_text(node, tag) {
            self.no_label_text = self.no_label_text.saturating_sub(1);
        }
        match tag {
            "form" => {
                let index = self.form_index.get(&node.id().index());
                if index.is_some() && index == self.open_forms.last() {
                    self.open_forms.pop();
                }
            }
            "label" => {
                if self
                    .open_labels
                    .last()
                    .is_some_and(|(label, _, _)| label.id() == node.id())
                    && let Some((label, text, _)) = self.open_labels.pop()
                {
                    // A label inside another is part of its text.
                    if let Some((_, outer, _)) = self.open_labels.last_mut() {
                        outer.push(&text.text);
                    }
                    if !text.text.is_empty() {
                        self.label_texts
                            .insert(label.id().index(), truncate_name(text.text));
                    }
                }
            }
            "fieldset" if node.has_attr("disabled") => {
                self.disabled = self.disabled.saturating_sub(1);
            }
            "legend" if first_legend_of_disabled(node) => self.disabled += 1,
            "optgroup" if node.has_attr("disabled") => {
                self.disabled_groups = self.disabled_groups.saturating_sub(1);
            }
            "select" => {
                self.selects.pop();
            }
            _ => {}
        }
        if tags::display(tag) != Display::Inline {
            self.label_space();
        }
    }

    /// A block starts or ends: the next words of the label around it are a
    /// new word.
    fn label_space(&mut self) {
        if let Some((_, label, _)) = self.open_labels.last_mut() {
            label.space = true;
        }
    }

    /// The form a control belongs to.
    fn owner(&self, node: NodeRef<'a>) -> Option<usize> {
        match node.attr("form") {
            Some(id) => self
                .ids
                .get(id)
                .and_then(|el| self.form_index.get(&el.id().index()))
                .copied(),
            None => self.open_forms.last().copied(),
        }
    }

    /// An `<input>`, `<select>`, `<textarea>` or `<button>`.
    fn control(&mut self, node: NodeRef<'a>, tag: &str, urls: &Urls<'_>) {
        let kind = match tag {
            "input" => input_type(node),
            "select" if node.has_attr("multiple") => "select-multiple",
            "select" => "select-one",
            "textarea" => "textarea",
            // A `<button>`'s type, by the same rule: submit unless it says
            // reset or button.
            _ => match node.attr("type") {
                Some(t) if t.eq_ignore_ascii_case("reset") => "reset",
                Some(t) if t.eq_ignore_ascii_case("button") => "button",
                _ => "submit",
            },
        };
        let owner = self.owner(node);
        if tag == "select" {
            let slot = owner.and_then(|f| Some((f, self.forms.get(f)?.fields.len())));
            self.selects.push(slot);
        }
        // The first control inside a label without `for` is the one it
        // labels; hidden inputs are not labelable.
        let mut wrap = None;
        if kind != "hidden"
            && let Some((label, _, used)) = self.open_labels.last_mut()
        {
            if !*used && !label.has_attr("for") {
                wrap = Some(*label);
            }
            *used = true;
        }
        let Some((owner, form)) = owner.and_then(|f| Some((f, self.forms.get_mut(f)?))) else {
            return;
        };
        let disabled = node.has_attr("disabled") || self.disabled > 0;
        match kind {
            "submit" | "image" => {
                self.buttons.push((owner, form.submit_buttons.len()));
                form.submit_buttons.push(SubmitButton {
                    node,
                    name: node.attr("name"),
                    value: node.attr("value"),
                    label: String::new(),
                    action: node.attr("formaction").map(|a| urls.action(a)),
                    method: node.attr("formmethod").map(method),
                    disabled,
                });
            }
            "reset" | "button" => {}
            _ => {
                let value = match kind {
                    "textarea" => node.text_content(),
                    "checkbox" | "radio" => String::from(node.attr("value").unwrap_or("on")),
                    "file" => String::new(),
                    _ => String::from(node.attr("value").unwrap_or("")),
                };
                self.fields.push((owner, form.fields.len(), wrap));
                form.fields.push(FormField {
                    node,
                    name: node.attr("name"),
                    kind,
                    label: None,
                    value,
                    checked: matches!(kind, "checkbox" | "radio") && node.has_attr("checked"),
                    required: node.has_attr("required"),
                    disabled,
                    readonly: tag != "select" && node.has_attr("readonly"),
                    options: Vec::new(),
                });
            }
        }
    }

    /// An `<option>` of the innermost open `<select>` (`slot`: its field).
    fn option(&mut self, node: NodeRef<'a>, slot: Option<(usize, usize)>) {
        let Some(field) = slot.and_then(|(form, index)| {
            self.forms
                .get_mut(form)
                .and_then(|f| f.fields.get_mut(index))
        }) else {
            return;
        };
        let text = collapse(&node.text_content());
        let label = node
            .attr("label")
            .map(collapse)
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| text.clone());
        field.options.push(SelectOption {
            value: node.attr("value").map_or(text, String::from),
            label,
            selected: node.has_attr("selected"),
            disabled: node.has_attr("disabled") || self.disabled_groups > 0,
        });
    }
}

/// Whether `legend` is the first `<legend>` child of a `<fieldset
/// disabled>`, whose content stays enabled.
fn first_legend_of_disabled(legend: NodeRef<'_>) -> bool {
    legend.parent().is_some_and(|fieldset| {
        fieldset.tag_name() == Some("fieldset")
            && fieldset.has_attr("disabled")
            && fieldset
                .child_elements()
                .find(|c| c.tag_name() == Some("legend"))
                .is_some_and(|first| first.id() == legend.id())
    })
}

/// `value` collapsed and cut to a name, if not empty.
fn name_from(value: &str) -> Option<String> {
    let value = collapse(value);
    (!value.is_empty()).then(|| truncate_name(value))
}

/// A field's label (see [`FormField::label`]); `wrap` is the `<label>`
/// around it that labels it.
fn field_label<'a>(
    field: &FormField<'a>,
    wrap: Option<NodeRef<'a>>,
    ids: &BTreeMap<&'a str, NodeRef<'a>>,
    labels_for: &BTreeMap<&'a str, Vec<NodeRef<'a>>>,
    label_texts: &BTreeMap<usize, String>,
) -> Option<String> {
    if field.kind == "hidden" {
        return None;
    }
    let node = field.node;
    if let Some(refs) = node.attr("aria-labelledby") {
        let parts: Vec<String> = refs
            .split(is_space)
            .filter_map(|id| ids.get(id))
            .map(|el| head_text(*el))
            .filter(|t| !t.is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(truncate_name(parts.join(" ")));
        }
    }
    if let Some(name) = node.attr("aria-label").and_then(name_from) {
        return Some(name);
    }
    // `<label for>` labels the first element with that id only.
    let first_with_id = node
        .attr("id")
        .filter(|id| ids.get(id).is_some_and(|first| first.id() == node.id()));
    let by_for = first_with_id
        .and_then(|id| labels_for.get(id))
        .and_then(|labels| {
            labels
                .iter()
                .find_map(|label| label_texts.get(&label.id().index()))
        });
    if let Some(text) = by_for.or_else(|| wrap.and_then(|l| label_texts.get(&l.id().index()))) {
        return Some(text.clone());
    }
    node.attr("placeholder")
        .and_then(name_from)
        .or_else(|| node.attr("title").and_then(name_from))
}

/// A submit button's label (see [`SubmitButton::label`]).
fn button_label(node: NodeRef<'_>) -> String {
    let attr = |name| node.attr(name).and_then(name_from);
    let label = if node.tag_name() == Some("button") {
        attr("aria-label")
            .or_else(|| Some(head_text(node)).filter(|t| !t.is_empty()))
            .map(truncate_name)
            .or_else(|| attr("title"))
            .or_else(|| attr("value"))
    } else if input_type(node) == "image" {
        attr("aria-label")
            .or_else(|| attr("alt"))
            .or_else(|| attr("title"))
            .or_else(|| attr("value"))
    } else {
        attr("aria-label").or_else(|| attr("value"))
    };
    label.unwrap_or_else(|| String::from("Submit"))
}

/// Settle which options of a `<select>` are selected, and its value.
fn finish_select(field: &mut FormField<'_>) {
    if field.kind == "select-one" {
        match field.options.iter().rposition(|o| o.selected) {
            Some(last) => {
                for (i, option) in field.options.iter_mut().enumerate() {
                    option.selected = i == last;
                }
            }
            None => {
                // A list box (`size` above 1) shows no default choice.
                let list_box = field
                    .node
                    .attr("size")
                    .and_then(|s| s.trim_matches(is_space).parse::<u32>().ok())
                    .is_some_and(|size| size > 1);
                if !list_box && let Some(first) = field.options.iter_mut().find(|o| !o.disabled) {
                    first.selected = true;
                }
            }
        }
    }
    field.value = field
        .options
        .iter()
        .find(|o| o.selected)
        .map(|o| o.value.clone())
        .unwrap_or_default();
}

/// Of several checked radio buttons with the same name, only the last stays
/// checked (checking one unchecks the others of its group).
fn uncheck_radio_groups(fields: &mut [FormField<'_>]) {
    let mut checked: BTreeMap<&str, usize> = BTreeMap::new();
    let mut uncheck = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        if field.kind == "radio"
            && field.checked
            && let Some(name) = field.name.filter(|n| !n.is_empty())
            && let Some(before) = checked.insert(name, i)
        {
            uncheck.push(before);
        }
    }
    for i in uncheck {
        if let Some(field) = fields.get_mut(i) {
            field.checked = false;
        }
    }
}
