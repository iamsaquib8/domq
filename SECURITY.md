# Security policy

## Supported versions

Security fixes are released for the latest minor version of each package:

| package | supported |
|---|---|
| `domq` (crate) | 0.7.x |
| `domq-derive` (crate) | 0.7.x |
| `domq-cli` (crate / binaries, including `domq mcp`) | 0.7.x |
| `domq-wasm` (npm) | 0.7.x |
| `domq` (PyPI) | 0.7.x |

## What counts as a vulnerability

domq parses untrusted input by design, so these are treated as security
issues:

- a **panic**, abort, or stack overflow on any input (HTML or selector string);
- an **infinite loop**, or time/memory use far out of proportion to the input
  size (denial of service);
- anything that makes the CLI read or write files other than the ones it was
  given.

The crate contains no `unsafe` code (`#![forbid(unsafe_code)]`), so memory
corruption in the library itself is not expected.

**Not in scope:** domq is **not an HTML sanitizer**. It is a forgiving,
non-WHATWG parser, and its tree can differ from what a browser builds. Output
that is dangerous when inserted into a web page is not a vulnerability in this
crate. If you need to clean untrusted HTML, use
[`ammonia`](https://crates.io/crates/ammonia).

## `domq mcp`: files and sockets

`domq mcp` reads no files and opens no sockets unless told to.

- **`--allow-read DIR`** lets the tools read a page from a file under DIR
  (repeatable). A `path` with a `..` component is refused; any other is
  canonicalized (symlinks resolved) and must lie inside a canonicalized
  allowed directory, compared component by component, and be a regular file
  no larger than `--max-input-bytes`. Reading a file outside the allowed
  directories this way is a vulnerability: please report it. The check and
  the read are separate steps, so someone who can write to an allowed
  directory while the server runs could swap a checked file for a symlink
  in between: allow only directories that you, and the tool that saves
  pages there, write to. The model chooses the paths, so anything in those
  directories is readable by it.
- **`domq mcp --http ADDR`** and **`domq serve ADDR`** listen for HTTP
  without authentication or TLS. A bare port binds `127.0.0.1`; any other
  address must be named (`0.0.0.0:8808`) and prints a warning, and then
  anyone who can reach it can use the tools and the `--allow-read` files.
  Requests whose `Origin` is not a localhost page are refused, and on a
  loopback address so are requests for any other `Host`, so a web page
  cannot reach the server through DNS rebinding; getting past either check
  is a vulnerability. Request heads (64 KiB), bodies (six times
  `--max-input-bytes` plus 1 MiB), time per request (30 s) and concurrent
  connections (64) are limited. Put a proxy with authentication in front
  before exposing it beyond the machine.

## Reporting

Please report privately, not in a public issue, using GitHub's
**[Report a vulnerability](https://github.com/iamsaquib8/domq/security/advisories/new)**
form (Security tab → Advisories). If that form is not available, open a
minimal public issue stating only that you need a private contact channel — do
not post exploit details or reproducer inputs publicly.

Include the input that triggers the problem (attach it as a file if it's large
or binary), the version, and the target (native, wasm, CLI). You'll get an
acknowledgement within a week. Once a fix is released, the issue is disclosed
in a GitHub security advisory and credited to you unless you'd rather not be
named.
