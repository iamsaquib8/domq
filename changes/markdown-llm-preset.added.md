An LLM preset for Markdown and a token estimate. `MarkdownOptions::llm()` (and
the new `MarkdownOptions::minimal` option it turns on) leaves out empty links,
links within the page and heading permalinks, links whose text is their URL,
`javascript:` links, tracking parameters (`utm_*`, `gclid`, `fbclid`,
`msclkid`, …), SVG images and `data:` URIs, and writes images as their alt
text. `domq::estimated_tokens(text)` estimates a text's size in tokens (about
four ASCII characters, three other characters or one CJK character a token; a
documented heuristic, not a tokenizer). In the CLI `--llm` and `--tokens`; in
MCP `preset: "llm"` on `markdown` and `chunks`, which also return
`estimated_tokens`; in Python `preset="llm"` and `domq.estimated_tokens()`
([#192](https://github.com/iamsaquib8/domq/issues/192)).
