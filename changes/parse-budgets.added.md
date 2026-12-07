`domq::parse_with(html, &ParseOptions)` parses within limits on the input's
size (`max_input_bytes`), the number of nodes (`max_nodes`) and how deep
elements nest (`max_depth`), for servers and crawlers that parse pages they
did not write. What is past a limit is left out (whole elements, never half
of one), the tree stays well-formed, and `Dom::truncated()` says so. `parse`
is unchanged. `domq mcp` parses every page within 10 MiB, 1,000,000 nodes and
a depth of 512, and marks a result from a page over that budget with a note
for the model and `input_truncated: true` ([#182](https://github.com/iamsaquib8/domq/issues/182)).
