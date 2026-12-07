An LLM preset for Markdown and a token estimate. `MarkdownOptions::minimal`
leaves out empty links, links within the page and heading permalinks, links
whose text is their URL, `javascript:` links, tracking parameters (`utm_*`,
`gclid`, `fbclid`, `msclkid`, …) and SVG images; `MarkdownOptions::llm()`
turns `minimal` on and also sets `ImageStyle::AltOnly` and `drop_data_uris` to
drop `data:` URIs and write images as their alt text.
`domq::estimated_tokens(text)` estimates a text's size in tokens (about four
ASCII characters, three other characters or one CJK character a token; a
documented heuristic, not a tokenizer). In the CLI `--llm` and `--tokens`; in
MCP `preset: "llm"` on `markdown` and `chunks`, which also return
`estimated_tokens`; in Python `preset="llm"` and `domq.estimated_tokens()`
([#192](https://github.com/iamsaquib8/domq/issues/192)).
