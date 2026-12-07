Markdown house style: `MarkdownOptions` gains `heading_style` (`HeadingStyle::Atx`
or `HeadingStyle::Setext`), `bullet` (`-`, `*` or `+`), `emphasis` (`*` or `_`),
`fence` (`` ` `` or `~`), `keep_tags` (elements written as raw HTML, say
`sup` or `video`), `skip_tags` (elements left out with their content, say `nav`
or `aside`) and `wrap` (paragraphs wrapped at a width with soft line breaks,
so the Markdown renders the same). Chunks keep `#` headings and backtick fences,
which they are cut at. In the CLI `--markdown-headings`, `--markdown-bullet`,
`--markdown-emphasis`, `--markdown-fence`, `--markdown-keep`, `--markdown-skip`
and `--wrap` (now for `-m` too); in MCP `skip_tags` and `keep_tags` on
`markdown` and `chunks`; in Python the keywords `heading_style`, `bullet`,
`emphasis`, `fence`, `keep_tags`, `skip_tags` and `wrap`
([#191](https://github.com/iamsaquib8/domq/issues/191)).
