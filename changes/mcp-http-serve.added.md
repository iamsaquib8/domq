`domq mcp --http ADDR` serves the MCP tools over the Streamable HTTP transport
(one stateless `/mcp` endpoint with JSON responses) for hosted agents and
clients that cannot start a process, and `domq serve [ADDR]` offers them as a
small REST API (`POST /markdown`, `/extract`, …, with the arguments as a JSON
body or the HTML as the body). Both are hand-rolled on `std::net`, bind to
127.0.0.1 unless told otherwise, refuse requests from other origins and for
other `Host` names (DNS rebinding), and limit request size, time and
concurrent connections; there is no authentication
([#238](https://github.com/iamsaquib8/domq/issues/238)).
