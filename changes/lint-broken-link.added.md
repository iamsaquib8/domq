CLI: `domq lint` checks the links of static sites: in files (not stdin), a
relative `href`, `src`, `srcset`, `poster` or `data` URL that names no file is
a `broken-link` error, and a `#fragment` into another page that has no such id
is a `missing-anchor` warning. URLs resolve as a static host serves them:
without the query and fragment, percent-decoded, a directory standing for its
`index.html` and `NAME` for `NAME.html`. Paths starting with `/` are checked
against `--root DIR`. No network is used ([#217](https://github.com/iamsaquib8/domq/issues/217)).
