`domq mcp` binds a cursor to the call that made it. The `next_cursor` of the
list tools (`select`, `links`, `chunks`, `outline`, `tables`, `extract` and
`lint`) now carries a checksum of the tool, the arguments that decide what
the list is and the page it read, so a cursor passed with another tool,
another page or another set of arguments is refused with a tool error
instead of returning a page of a list that was never asked for. The same
call with the next cursor still gets the next page, with no state on the
server. `limit` is the one argument that may change between pages: it
cuts the list into pages, it does not change what the list is.
