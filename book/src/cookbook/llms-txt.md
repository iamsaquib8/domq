# llms.txt for a docs site

**Goal.** Give AI agents a map of your documentation: an
[`llms.txt`](https://llmstxt.org) index of the pages, with a one-line summary
each, and an `llms-full.txt` with all of their content as Markdown, made from
the site you already build. No crawler and no plugin per site generator: `domq
llms-txt` reads the HTML files of the build, locally.

## Docusaurus

```sh
npm run build
domq llms-txt build --base-url https://docs.example.com/ --exclude blog/tags
```

`build/llms.txt` and `build/llms-full.txt` are written next to the pages, so
the deploy serves them from the site's root. For a site under a path (GitHub
Pages' `baseUrl: '/my-project/'`), give that URL:
`--base-url https://me.github.io/my-project/`.

On a build of the classic template it writes:

```markdown
# My Site

> Dinosaurs are cool

## Pages

- [Hello from My Site](https://docs.example.com/)

## Blog

- [First Blog Post](https://docs.example.com/blog/first-post/)
- [Welcome](https://docs.example.com/blog/welcome/)

## Docs

- [Tutorial Intro](https://docs.example.com/docs/intro/): Let's discover Docusaurus in less than 5 minutes.
- [Create a Page](https://docs.example.com/docs/tutorial/create-a-page/): Add Markdown or React files to src/pages.
```

and `llms-full.txt` starts with the same heading and summary, then has each
page's main content, without the navigation, sidebar or footer:

```markdown
# Tutorial Intro

Source: https://docs.example.com/docs/intro/

Let's discover **Docusaurus in less than 5 minutes**, then [create a page](https://docs.example.com/docs/tutorial/create-a-page/) or read below.

## Getting Started
...
```

## MkDocs

```sh
mkdocs build
domq llms-txt site --base-url https://docs.example.com/
```

Every MkDocs page carries the site's description, so it is the summary under
the heading and not repeated on each line; the ` - Site name` part of the
titles is taken off:

```markdown
# MkDocs

> Project documentation with Markdown.

## Pages

- [Welcome to MkDocs](https://docs.example.com/)
- [Getting Started](https://docs.example.com/getting-started/)

## User guide

- [Configuration](https://docs.example.com/user-guide/configuration/)
- [Writing Your Docs](https://docs.example.com/user-guide/writing-your-docs/)
```

The same works for Hugo (`public/`), Astro (`dist/`), Sphinx
(`_build/html/`), Jekyll (`_site/`) and any other generator that writes HTML
files.

## What it reads

- **The name** under `#`: `--title`, else the home page's `og:site_name`, else
  the name the page titles share (`Intro | My Site`), else the home page's
  `<title>`. **The summary** under it: `--description`, else the home page's
  meta description.
- **Each page**: its `<title>` without the shared site name (or its `<h1>`),
  its meta description, and its URL, which is its path in the build without
  `index.html`, after `--base-url` (without it, links start with `/`).
- **Sections**: a top-level directory with several pages is a section of its
  own (`docs/` is "Docs", `user-guide/` "User guide"); the other pages are
  "Pages". Pages matched by `--optional` go in the "Optional" section, which
  the proposal reserves for what an agent may skip:
  `--optional 'blog/**'`.
- **Left out**: `404.html`, redirect stubs (`<meta http-equiv="refresh">`),
  pages marked `noindex`, pages with nothing to read, and what `--exclude`
  matches (`--exclude blog/tags` leaves out everything under `blog/tags/`).

## Choosing the order

By default the pages go in the order of their URLs, so a directory's index
comes before its pages. To put the most useful pages first, name them, as
files, directories or quoted patterns relative to the site:

```sh
domq llms-txt build -b https://docs.example.com/ \
  docs/intro/index.html 'docs/**' index.html --optional 'blog/**' blog
```

Each page is listed once, where it is first named; pages not named are left
out. `-o DIR` writes the two files somewhere else.

## Reference

[Command line](../cli.md#domq-llms-txt) for every option,
[Turn a page into Markdown for an LLM](reader-mode.md) for how the main content
is found and converted.
