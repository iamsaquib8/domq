Text options: `TextOptions` and `Dom::to_text_with` / `NodeRef::to_text_with`
lay plain text out for a terminal or an email preview. `wrap(width)` wraps
running text at spaces (`<pre>` text and tables are kept as they are),
`aligned_tables(true)` writes each table as a grid of aligned columns (from
`table_rows()`, so spans keep their columns; a layout table holding other
tables is written as usual), `form_fields(true)` shows inputs as `[ value ]`,
checkboxes and radio buttons as `[x]` / `( )`, a `<select>` as `[ option ]`
and a `<textarea>` as `[ text ]`, and `noscript(bool)` always shows or hides
`<noscript>` content instead of deciding by how much text it holds. The
defaults give exactly `to_text()`. In the CLI `--wrap N` and
`--align-tables` (both imply `-t`)
([#200](https://github.com/iamsaquib8/domq/issues/200)).
