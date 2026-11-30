CLI: `domq lint` findings can be suppressed in the page with
`<!-- domq-disable-next-line RULE -->` (the next line) or
`<!-- domq-disable RULE -->` … `<!-- domq-enable -->` (a region); without rule
names they cover every rule, and a reason may follow `--`. A suppression that
suppresses nothing, or names an unknown rule, is reported as an
`unused-suppression` note. Rule levels can live in a `.domqlint` file
(`RULE = off|note|warning|error` per line), read from the current directory or
the nearest parent, or named with `--config FILE` (`--no-config` reads none);
`--allow` and `--deny` override it. The `lint` MCP tool honours the same
comments ([#163](https://github.com/iamsaquib8/domq/issues/163)).
