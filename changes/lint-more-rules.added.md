CLI: `domq lint` has thirteen new rules. Errors: `html-lang` (`<html>` without
a valid `lang`), `missing-title` (a document without a `<title>`; fragments are
not checked), `form-label` (an `<input>`, `<select>` or `<textarea>` that
nothing labels), `iframe-title`, `nested-interactive` (a link, button or form
control inside a link or button), `invalid-role` and `invalid-aria-attr` (with
the likely name: `aria-labeledby` → `aria-labelledby`). Warnings:
`positive-tabindex`, `table-header` (a table of two or more rows and columns
without `<th>`) and `deprecated-element` (`<center>`, `<font>`, `<marquee>`, …).
Notes: `img-dimensions` (an `<img>` without `width` and `height`),
`button-type` (a `<button>` in a form without `type`) and `target-blank`
(`target=_blank` to an http(s) URL without `rel=noopener`, or with
`rel=opener`). Content inside an element with an inline `display: none` or
`visibility: hidden` style now counts as hidden, like `hidden`, so it needs no
name, `alt`, label or title ([#214](https://github.com/iamsaquib8/domq/issues/214)).
