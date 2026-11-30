CLI: `domq diff A B` compares two HTML documents by their structure and prints
each change with a CSS path to it and its line in both files: changed text,
changed attributes, and elements added or removed. Attribute order, the order of
class names, whitespace in text (not in `<pre>` or `<textarea>`), comments
(unless `--comments`) and the doctype are not changes, so snapshot tests of
rendered pages fail on content rather than formatting. `--json` prints the
changes as an array, `-q` / `--brief` only says whether the files differ, and
the exit code is `0` (same), `1` (different) or `2` (trouble), as with `diff`.
Child lists are aligned with Myers' algorithm on subtree hashes, with a cap on
the work, so large documents stay fast ([#221](https://github.com/iamsaquib8/domq/issues/221)).
