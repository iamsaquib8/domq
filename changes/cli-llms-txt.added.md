CLI: `domq llms-txt DIR` writes `llms.txt` and `llms-full.txt` for a static
site that is already built (Docusaurus, MkDocs, Hugo, Astro, Sphinx, …),
following the llms.txt proposal: the site's name and summary, then each page as
`- [title](url): description` in a section per top-level directory, and every
page's main content as Markdown (with the LLM preset, links absolute). Titles
lose the site name they share, URLs are the pages' paths after `--base-url`, and
404 pages, redirects, `noindex` pages and pages without content are left out.
`--exclude` and `--optional` take path patterns, `PAGE` arguments choose the
pages and their order, and `--title`, `--description` and `-o` override the
rest. It shares directory walking and glob patterns with `domq lint`
([#216](https://github.com/iamsaquib8/domq/issues/216)).
