A URL pass that edits every URL in a document in place: `Dom::absolutize_urls(base)`
resolves them against the page URL and its `<base href>`, `Dom::strip_tracking_params()`
removes `utm_*`, `gclid`, `fbclid` and the other tracking parameters the Markdown
LLM preset drops (one shared list), and `Dom::rewrite_urls(|url| …)` hands each
URL to a closure; each returns how many attribute values changed. They read one
list of URL-bearing attributes, which `Dom::links`, `Dom::resources`, the CLI and
the MCP server now share. CLI: `--strip-tracking`, and `-b` / `-B` (and the MCP
`base_url`) also make absolute what they used to miss: `imagesrcset` on `<link>`,
`xlink:href` on SVG `<a>`, `<image>` and `<use>`, `ping`, `background` on `<body>`
and table elements, `data-src`, CSS `url()` in `style` attributes and the URL of a
`<meta http-equiv="refresh">` ([#229](https://github.com/iamsaquib8/domq/issues/229)).
