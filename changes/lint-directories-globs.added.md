CLI: `domq lint DIR` checks every `.html` and `.htm` file under the directory,
and a quoted glob pattern such as `'public/**/*.html'` (`*`, `?`, `**`) is
expanded by `domq` itself, so it works in every shell and on Windows. Files go
in sorted order, names starting with a dot are skipped, and a directory or
pattern without files exits with 2 ([#154](https://github.com/iamsaquib8/domq/issues/154)).
