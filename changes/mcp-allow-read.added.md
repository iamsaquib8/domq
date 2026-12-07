`domq mcp --allow-read DIR` (repeatable; off by default) lets every tool take
the `path` of a file under DIR instead of `html`, so an agent that saved a
page with a fetch tool need not copy its markup into the call. A `path` with
`..`, one that resolves (symlinks followed) outside the allowed directories,
anything but a regular file, and a file larger than `--max-input-bytes` are
refused with a tool error; files are decoded like the CLI's own input
([#44](https://github.com/iamsaquib8/domq/issues/44)).
