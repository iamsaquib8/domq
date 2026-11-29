//! `Dom::forms`: actions, methods, fields, labels, values and buttons.

use domq::{FormField, parse};

/// `(name, kind, label, value)` of each field of the first form.
fn fields(html: &str) -> Vec<(String, &'static str, Option<String>, String)> {
    let dom = parse(html);
    let forms = dom.forms(None);
    forms[0]
        .fields
        .iter()
        .map(|f| {
            (
                f.name.unwrap_or("").to_string(),
                f.kind,
                f.label.clone(),
                f.value.clone(),
            )
        })
        .collect()
}

fn field(
    name: &str,
    kind: &'static str,
    label: Option<&str>,
    value: &str,
) -> (String, &'static str, Option<String>, String) {
    (
        name.to_string(),
        kind,
        label.map(String::from),
        value.to_string(),
    )
}

#[test]
fn inputs_of_every_type() {
    let types = [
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
    ];
    let mut html = String::from("<form>");
    for ty in types {
        html.push_str(&format!(
            r#"<input type="{}" name="{ty}" value="v-{ty}">"#,
            ty.to_uppercase()
        ));
    }
    // Buttons are not fields.
    html.push_str(
        r#"<input type=submit name=s value=Go><input type=image name=i alt=Send src=x.png>"#,
    );
    html.push_str(r#"<input type=reset><input type=button value=Help>"#);
    // No type, an unknown one, an obsolete one: text.
    html.push_str(
        r#"<input name=plain><input type=fancy name=fancy><input type=datetime name=old>"#,
    );
    html.push_str("</form>");

    let dom = parse(&html);
    let form = &dom.forms(None)[0];
    let kinds: Vec<_> = form.fields.iter().map(|f| f.kind).collect();
    let mut expected: Vec<&str> = types.to_vec();
    expected.extend(["text", "text", "text"]);
    assert_eq!(kinds, expected);
    for f in &form.fields[..types.len()] {
        let name = f.name.unwrap_or("");
        // A file input's value is never the attribute.
        let value = if name == "file" {
            String::new()
        } else {
            format!("v-{name}")
        };
        assert_eq!(f.value, value, "{name}");
    }
    let buttons: Vec<_> = form
        .submit_buttons
        .iter()
        .map(|b| (b.name, b.label.as_str()))
        .collect();
    assert_eq!(buttons, [(Some("s"), "Go"), (Some("i"), "Send")]);
}

#[test]
fn checkbox_and_radio_values_and_checkedness() {
    let dom = parse(
        r#"<form>
          <input type=checkbox name=a checked>
          <input type=checkbox name=b value=yes>
          <input type=radio name=size value=s checked>
          <input type=radio name=size value=m checked>
          <input type=radio name=size value=l>
          <input type=radio name=other value=x checked>
          <input type=text name=t checked>
        </form>"#,
    );
    let form = &dom.forms(None)[0];
    let state: Vec<_> = form
        .fields
        .iter()
        .map(|f| (f.value.as_str(), f.checked))
        .collect();
    assert_eq!(
        state,
        [
            ("on", true),
            ("yes", false),
            // Checking `m` unchecked `s`: one per group.
            ("s", false),
            ("m", true),
            ("l", false),
            ("x", true),
            // `checked` means nothing on a text field.
            ("", false),
        ]
    );
}

#[test]
fn selects() {
    let dom = parse(
        r#"<form>
          <select name=one><option value=a>A</option><option value=b>B</option></select>
          <select name=picked><option>x<option selected>y<option selected> z  z </select>
          <select name=skips><option disabled>No<option label="Yes please" value=y>yes</select>
          <select name=many multiple><option value=1 selected>One<option value=2>Two<option value=3 selected>Three</select>
          <select name=none multiple><option>p<option>q</select>
          <select name=box size=4><option>p<option>q</select>
          <select name=grouped>
            <optgroup label=Fruit><option>Apple</optgroup>
            <optgroup label=Veg disabled><option value=kale>Kale</optgroup>
          </select>
          <select name=empty></select>
        </form>"#,
    );
    let form = &dom.forms(None)[0];
    let by_name = |name: &str| -> &FormField<'_> {
        form.fields
            .iter()
            .find(|f| f.name == Some(name))
            .unwrap_or_else(|| panic!("no field {name}"))
    };
    let selected = |f: &FormField<'_>| -> Vec<String> {
        f.options
            .iter()
            .filter(|o| o.selected)
            .map(|o| o.value.clone())
            .collect()
    };

    let one = by_name("one");
    assert_eq!((one.kind, one.value.as_str()), ("select-one", "a"));
    assert_eq!(selected(one), ["a"]);

    // The last `selected` wins in a single-choice list; option text is
    // collapsed.
    let picked = by_name("picked");
    assert_eq!(picked.value, "z z");
    assert_eq!(selected(picked), ["z z"]);

    // A disabled first option is not the default; `label` is what shows.
    let skips = by_name("skips");
    assert_eq!(skips.value, "y");
    assert_eq!(skips.options[1].label, "Yes please");
    assert!(skips.options[0].disabled);

    let many = by_name("many");
    assert_eq!(many.kind, "select-multiple");
    assert_eq!(selected(many), ["1", "3"]);
    assert_eq!(many.value, "1");

    assert_eq!(by_name("none").value, "");
    assert!(selected(by_name("none")).is_empty());
    // A list box has no default choice.
    assert_eq!(by_name("box").value, "");

    let grouped = by_name("grouped");
    let options: Vec<_> = grouped
        .options
        .iter()
        .map(|o| (o.value.as_str(), o.disabled))
        .collect();
    assert_eq!(options, [("Apple", false), ("kale", true)]);
    assert_eq!(grouped.value, "Apple");

    assert!(by_name("empty").options.is_empty());
    assert_eq!(by_name("empty").value, "");
}

#[test]
fn textareas() {
    assert_eq!(
        fields(
            "<form><textarea name=bio>\nLine one\n  Line two</textarea><textarea name=e></textarea></form>"
        ),
        [
            // The newline right after the start tag is not part of the value.
            field("bio", "textarea", None, "Line one\n  Line two"),
            field("e", "textarea", None, ""),
        ]
    );
}

#[test]
fn labels_by_for_and_by_nesting() {
    assert_eq!(
        fields(
            r#"<form>
              <label for="e">E-mail
                address</label><input id="e" name="email">
              <label>Name <input name="name"></label>
              <label><input type=checkbox name=terms> I accept the <a href=/terms>terms</a></label>
              <label for="later">Later</label>
              <label>Country <select name="country"><option>France<option>Peru</select></label>
              <label>Bio<br><textarea name="bio">Hi there</textarea></label>
              <input id="later" name="later">
            </form>"#
        ),
        [
            field("email", "text", Some("E-mail address"), ""),
            field("name", "text", Some("Name"), ""),
            field("terms", "checkbox", Some("I accept the terms"), "on"),
            // The options and the value are not part of the label.
            field("country", "select-one", Some("Country"), "France"),
            field("bio", "textarea", Some("Bio"), "Hi there"),
            // A `for` label anywhere in the document.
            field("later", "text", Some("Later"), ""),
        ]
    );
}

#[test]
fn label_precedence_and_fallbacks() {
    assert_eq!(
        fields(
            r#"<form>
              <span id=h1>Billing</span><span id=h2>ZIP</span>
              <label for=zip>Postcode</label>
              <input id=zip name=zip aria-labelledby="h1 h2 missing" aria-label="Ignored">
              <label for=city>City</label><input id=city name=city aria-label="Town or city">
              <label>Wrapped <input id=w name=w></label><label for=w>By for</label>
              <input name=q placeholder="Search…" title="Search the site">
              <input name=t title="  Your   title ">
              <input name=none>
              <label for=dup>First</label><input id=dup name=dup1><input id=dup name=dup2>
              <label>A <input name=a> <input name=b></label>
              <label for=x>Points elsewhere <input name=inside></label>
              <input type=hidden name=h aria-label="Hidden">
              <label for=blank> </label><input id=blank name=blank placeholder=Fallback>
            </form>"#
        ),
        [
            field("zip", "text", Some("Billing ZIP"), ""),
            field("city", "text", Some("Town or city"), ""),
            field("w", "text", Some("By for"), ""),
            field("q", "text", Some("Search…"), ""),
            field("t", "text", Some("Your title"), ""),
            field("none", "text", None, ""),
            // `for` labels the first element with that id only.
            field("dup1", "text", Some("First"), ""),
            field("dup2", "text", None, ""),
            // A label without `for` labels the first control inside.
            field("a", "text", Some("A"), ""),
            field("b", "text", None, ""),
            // A label with `for` does not label what it wraps.
            field("inside", "text", None, ""),
            field("h", "hidden", None, ""),
            field("blank", "text", Some("Fallback"), ""),
        ]
    );
}

#[test]
fn long_labels_are_cut() {
    let long = "word ".repeat(40);
    let got = fields(&format!("<form><label>{long}<input name=x></label></form>"));
    let label = got[0].2.clone().unwrap();
    assert_eq!(label.chars().count(), 101);
    assert!(label.ends_with('…'));
}

#[test]
fn fields_outside_the_form_by_form_attribute() {
    let dom = parse(
        r#"<input name=before form=signup>
        <form id=signup action=/join><input name=inside><input name=elsewhere form=other></form>
        <form id=other action=/other></form>
        <input name=after form=signup>
        <button form=signup>Join</button>
        <div id=notaform></div><input name=nowhere form=notaform>
        <input name=missing form=nope>
        <input name=formless>"#,
    );
    let forms = dom.forms(Some("https://example.com/"));
    assert_eq!(forms.len(), 2);
    let names = |i: usize| -> Vec<&str> { forms[i].fields.iter().filter_map(|f| f.name).collect() };
    // Document order, wherever the field is.
    assert_eq!(names(0), ["before", "inside", "after"]);
    assert_eq!(names(1), ["elsewhere"]);
    assert_eq!(forms[0].submit_buttons[0].label, "Join");
    assert_eq!(forms[0].action, "https://example.com/join");
}

#[test]
fn nested_forms_own_their_fields() {
    // The parser keeps a nested <form>; a field belongs to the innermost.
    let dom =
        parse("<form id=a><input name=x><form id=b><input name=y></form><input name=z></form>");
    let forms = dom.forms(None);
    let names: Vec<Vec<&str>> = forms
        .iter()
        .map(|f| f.fields.iter().filter_map(|f| f.name).collect())
        .collect();
    assert_eq!(names, [vec!["x", "z"], vec!["y"]]);
}

#[test]
fn action_method_and_enctype() {
    let dom = parse(
        r#"<head><base href="/app/"></head>
        <form action="save" method="POST" enctype="MULTIPART/FORM-DATA"></form>
        <form method=dialog enctype=text/plain></form>
        <form action="   " method=put enctype=weird></form>
        <form action="https://other.example/x?y=1#z"></form>"#,
    );
    let forms = dom.forms(Some("https://example.com/page?id=7"));
    let got: Vec<_> = forms
        .iter()
        .map(|f| (f.action.as_str(), f.method, f.enctype))
        .collect();
    assert_eq!(
        got,
        [
            (
                "https://example.com/app/save",
                "post",
                "multipart/form-data"
            ),
            // No action: the page itself, not the <base href>.
            ("https://example.com/page?id=7", "dialog", "text/plain"),
            (
                "https://example.com/page?id=7",
                "get",
                "application/x-www-form-urlencoded"
            ),
            (
                "https://other.example/x?y=1#z",
                "get",
                "application/x-www-form-urlencoded"
            ),
        ]
    );
    // Without a base, actions stay as written and an empty one is empty.
    let unresolved: Vec<_> = parse("<form action=save></form><form></form>")
        .forms(None)
        .into_iter()
        .map(|f| f.action)
        .collect();
    assert_eq!(unresolved, ["save", ""]);
}

#[test]
fn submit_buttons() {
    let dom = parse(
        r#"<form action=/post method=post>
          <button>Send <b>now</b></button>
          <button type=SUBMIT name=op value=draft formaction="/draft" formmethod=GET>Draft</button>
          <button type=reset>Reset</button>
          <button type=button>Menu</button>
          <button type=whatever aria-label="Icon only"><svg></svg></button>
          <button title="By title"></button>
          <input type=submit>
          <input type=submit aria-label="Labelled" value=Go formmethod=nonsense>
          <input type=image src=go.png>
          <button disabled>Off</button>
        </form>"#,
    );
    let form = &dom.forms(Some("https://example.com/a/"))[0];
    let got: Vec<_> = form
        .submit_buttons
        .iter()
        .map(|b| (b.label.as_str(), b.action.as_deref(), b.method, b.disabled))
        .collect();
    assert_eq!(
        got,
        [
            ("Send now", None, None, false),
            (
                "Draft",
                Some("https://example.com/draft"),
                Some("get"),
                false
            ),
            ("Icon only", None, None, false),
            ("By title", None, None, false),
            ("Submit", None, None, false),
            ("Labelled", None, Some("get"), false),
            ("Submit", None, None, false),
            ("Off", None, None, true),
        ]
    );
    assert_eq!(form.submit_buttons[1].name, Some("op"));
    assert_eq!(form.submit_buttons[1].value, Some("draft"));
    // Buttons are never fields.
    assert!(form.fields.is_empty());
}

#[test]
fn required_disabled_readonly() {
    let dom = parse(
        r#"<form>
          <input name=a required>
          <input name=b disabled>
          <input name=c readonly>
          <select name=d readonly required><option>x</select>
          <fieldset disabled>
            <legend>Shipping <input name=in_legend></legend>
            <input name=off>
            <fieldset><legend>Inner</legend><input name=deep></fieldset>
            <legend><input name=second_legend></legend>
          </fieldset>
          <input name=on>
        </form>"#,
    );
    let form = &dom.forms(None)[0];
    let flags: Vec<_> = form
        .fields
        .iter()
        .map(|f| (f.name.unwrap_or(""), f.required, f.disabled, f.readonly))
        .collect();
    assert_eq!(
        flags,
        [
            ("a", true, false, false),
            ("b", false, true, false),
            ("c", false, false, true),
            // `readonly` does nothing on a select.
            ("d", true, false, false),
            // The first legend of a disabled fieldset stays enabled.
            ("in_legend", false, false, false),
            ("off", false, true, false),
            ("deep", false, true, false),
            ("second_legend", false, true, false),
            ("on", false, false, false),
        ]
    );
}

#[test]
fn hidden_content_counts_but_templates_do_not() {
    let dom = parse(
        r#"<form>
          <div hidden><input name=honeypot></div>
          <div style="display:none"><input type=hidden name=csrf value=abc></div>
          <template><input name=templated></template>
          <svg><form><input name=svg></form></svg>
        </form>
        <template><form><input name=t></form></template>
        <input name=formless>"#,
    );
    let forms = dom.forms(None);
    assert_eq!(forms.len(), 1);
    let names: Vec<_> = forms[0].fields.iter().filter_map(|f| f.name).collect();
    assert_eq!(names, ["honeypot", "csrf"]);
    assert!(
        parse("<input name=q><button>Go</button>")
            .forms(None)
            .is_empty()
    );
}

#[test]
fn product_page_add_to_cart() {
    let dom = parse(include_str!("pages/reader/product.html"));
    let page = "https://northbound.example/products/trailhead-28";
    let forms = dom.forms(Some(page));
    assert_eq!(forms.len(), 2);
    let form = &forms[0];
    assert_eq!(form.action, "https://northbound.example/cart/add");
    assert_eq!(form.method, "post");
    let got: Vec<_> = form
        .fields
        .iter()
        .map(|f| (f.name, f.kind, f.label.as_deref(), f.value.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (Some("colour"), "select-one", Some("Colour"), "Moss"),
            (Some("qty"), "number", Some("Quantity"), "1"),
        ]
    );
    let colours: Vec<_> = form.fields[0]
        .options
        .iter()
        .map(|o| o.label.as_str())
        .collect();
    assert_eq!(colours, ["Moss", "Slate", "Rust"]);
    assert_eq!(form.submit_buttons[0].label, "Add to cart");

    // The newsletter signup in the footer submits to the page itself.
    let signup = &forms[1];
    assert_eq!((signup.action.as_str(), signup.method), (page, "get"));
    assert_eq!(
        signup.fields[0].label.as_deref(),
        Some("Get trail reports and early access to sales:")
    );
    assert_eq!(signup.submit_buttons[0].label, "Subscribe");
}

#[test]
fn never_panics_on_odd_markup() {
    for html in [
        "",
        "<form",
        "<form><select><option>a<select><option>b</form>",
        "<label><label><input name=x></label>",
        "<form><legend><input></legend></form>",
        "<fieldset disabled><legend><fieldset disabled><legend><input form=f>",
        "<form id=f><option selected>stray</option><optgroup disabled><option>x",
        "<form><input type=\u{0}><select multiple size=-1><option value>",
        "</form><input form=''><form id=''>",
        include_str!("pages/messy.html"),
        include_str!("pages/blog.html"),
    ] {
        let dom = parse(html);
        for form in dom.forms(Some("https://example.com/")) {
            for f in &form.fields {
                assert!(f.label.as_ref().is_none_or(|l| l.chars().count() <= 101));
            }
        }
    }
}

#[test]
fn deep_documents_do_not_overflow() {
    let depth = 50_000;
    let mut html = String::from("<form>");
    for _ in 0..depth {
        html.push_str("<label><div>");
    }
    html.push_str("<input name=deep>");
    let dom = parse(&html);
    let forms = dom.forms(None);
    assert_eq!(forms[0].fields.len(), 1);
    assert_eq!(forms[0].fields[0].label, None);
}
