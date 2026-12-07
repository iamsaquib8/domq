Markdown with the page's metadata as YAML frontmatter: `Dom::to_markdown_document()`
and `to_markdown_document_with()`, the same on `NodeRef` (the whole page's
metadata over that node's Markdown) and `Metadata::to_markdown_document()`;
`--frontmatter` in the CLI, `frontmatter: true` on the MCP `markdown` tool and
`to_markdown(frontmatter=True)` in Python. The frontmatter holds the title,
canonical URL, author, publication date, description, language, site name,
image, keywords and word count; metadata strings (including `keywords`, which
is a YAML sequence of quoted strings) are double-quoted YAML strings, and
`word_count` is a YAML integer ([#193](https://github.com/iamsaquib8/domq/issues/193)).
