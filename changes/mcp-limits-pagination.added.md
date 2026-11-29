`domq mcp` bounds what one call can cost and return. `--max-input-bytes`
(default `10M`) refuses a larger page with a tool error, `--max-nodes` and
`--max-depth` set the parse budget, and `--max-output-bytes` (default `1M`)
turns a larger result into a tool error that asks for less; a JSON-RPC
message too large to hold such a page is refused unread. Long results now
come in pages: `markdown` and `text` take `max_chars` (default 40,000) and
`offset` and return `truncated`, `next_offset`, `total_chars` and
`estimated_tokens`; `select`, `links`, `chunks`, `outline`, `tables`,
`extract` and `lint` take `limit` and `cursor` and return `count` and
`next_cursor`. Lists longer than the default `limit` (50 matches, 200 links,
outline items or findings, 20 chunks or tables, 100 objects) are cut there
unless asked for more ([#33](https://github.com/iamsaquib8/domq/issues/33)).
