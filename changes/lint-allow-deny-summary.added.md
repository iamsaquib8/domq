CLI: `domq lint --allow RULE` stops reporting a rule and `--deny RULE` reports
it as an error, so that it fails the run; both repeat, take comma-separated
lists, and reject unknown rule names. When anything was reported, a summary
line (`2 errors, 1 warning, 0 notes in 4 files`) follows on stderr, and
`--summary` prints it in every format ([#162](https://github.com/iamsaquib8/domq/issues/162)).
