//! `domq mcp --http ADDR` and `domq serve ADDR`: the tools over HTTP.
//!
//! A deliberately small HTTP/1.1 server on `std::net` (no dependencies):
//! one thread per connection, at most [`MAX_CONNECTIONS`] at once,
//! keep-alive, `Content-Length` and chunked request bodies, `Expect:
//! 100-continue`, and hard limits on the request head, the body (the size
//! of a message `domq mcp` would read) and the time a request may take.
//!
//! * **MCP** (`domq mcp --http`): the Streamable HTTP transport, stateless.
//!   One endpoint, `/mcp`: a POST carries a JSON-RPC message, and the reply
//!   comes back as `application/json` (202 with no body for notifications).
//!   The server offers no SSE stream, so GET is 405, and it hands out no
//!   session ids.
//! * **REST** (`domq serve`): `POST /TOOL` with the tool's arguments as a
//!   JSON object, or as query parameters with the HTML as the body; the
//!   answer is the tool's JSON result.
//!
//! Both refuse requests from web pages whose `Origin` is not localhost, and
//! — on a loopback address — requests for any `Host` but localhost, so a
//! page on another site cannot reach the server through DNS rebinding (the
//! MCP spec requires the `Origin` check).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::args::McpOptions;
use crate::json::{self, Value};
use crate::mcp;

/// The most connections served at once; more get a 503.
const MAX_CONNECTIONS: usize = 64;
/// How long one request may take to arrive, head and body, counted from
/// its first byte (or from the end of the previous one on a kept-alive
/// connection).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long writing a response may block.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// The largest request line plus headers.
const MAX_HEAD_BYTES: usize = 64 << 10;
/// The most header lines.
const MAX_HEADERS: usize = 100;

/// What the server serves.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum App {
    /// MCP's Streamable HTTP transport, at `/mcp`.
    Mcp,
    /// `domq serve`: `POST /TOOL`.
    Rest,
}

/// What every connection shares.
struct Server {
    app: App,
    opts: McpOptions,
    /// The listener is on a loopback address: `Host` must name it.
    loopback: bool,
    /// The largest request body.
    max_body: usize,
}

/// Listen on `addr` and serve `app` until the process is stopped.
pub fn serve(addr: &str, opts: &McpOptions, app: App) -> ExitCode {
    let name = match app {
        App::Mcp => "domq mcp",
        App::Rest => "domq serve",
    };
    let listener = match TcpListener::bind(addr) {
        Ok(listener) => listener,
        Err(e) => {
            warn!("{name}: cannot listen on {addr}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let local = match listener.local_addr() {
        Ok(local) => local,
        Err(e) => {
            warn!("{name}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let path = match app {
        App::Mcp => "/mcp",
        App::Rest => "/",
    };
    // The first line on stderr: where to connect (tests read the port here).
    warn!("{name}: listening on http://{local}{path}");
    if !local.ip().is_loopback() {
        warn!(
            "{name}: {local} is not a loopback address: anyone who can reach it can use the \
             tools{}, without authentication",
            if opts.allow_read.is_empty() {
                ""
            } else {
                " and read the --allow-read files"
            }
        );
    }
    let server = Arc::new(Server {
        app,
        opts: opts.clone(),
        loopback: local.ip().is_loopback(),
        max_body: mcp::max_message_bytes(opts),
    });
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            continue;
        };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
            let busy = Response::error(503, "too many connections; try again", app);
            let _ = busy.write(&mut stream, true, None);
            continue;
        }
        let server = Arc::clone(&server);
        let slot = Slot(Arc::clone(&active));
        // A thread that cannot be started drops the closure, and the slot.
        let _ = std::thread::Builder::new()
            .name("domq-http".into())
            .spawn(move || {
                let _slot = slot;
                connection(stream, &server);
            });
    }
    ExitCode::SUCCESS
}

/// A connection being served: one of the [`MAX_CONNECTIONS`], given back
/// when dropped.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A request as read.
struct Request {
    method: String,
    path: String,
    query: String,
    /// Header names lower-cased, in order.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// The client asked to close the connection after this request.
    close: bool,
}

impl Request {
    /// The first header `name` (lower case).
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The media type of the body, lower-cased, without parameters.
    fn content_type(&self) -> String {
        self.header("content-type")
            .and_then(|t| t.split(';').next())
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
    }
}

/// A response to write.
struct Response {
    status: u16,
    body: String,
    /// Extra headers.
    headers: Vec<(&'static str, String)>,
}

impl Response {
    fn json(status: u16, body: String) -> Response {
        Response {
            status,
            body,
            headers: Vec::new(),
        }
    }

    /// An error: a JSON-RPC error for MCP, `{"error": message}` for REST.
    fn error(status: u16, message: &str, app: App) -> Response {
        let body = match app {
            App::Mcp => mcp::invalid_request(message),
            App::Rest => {
                let mut out = json::Object::default();
                out.field("error", &json::string(message));
                out.finish()
            }
        };
        Response::json(status, body)
    }

    fn with(mut self, name: &'static str, value: &str) -> Response {
        self.headers.push((name, value.to_string()));
        self
    }

    /// Write it, saying whether the connection closes after it, with the
    /// CORS header for an allowed browser `origin`.
    fn write(&self, stream: &mut TcpStream, close: bool, origin: Option<&str>) -> io::Result<()> {
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        if !self.body.is_empty() {
            head.push_str("Content-Type: application/json\r\n");
        }
        head.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        for (name, value) in &self.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(origin) = origin {
            head.push_str(&format!(
                "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n"
            ));
        }
        head.push_str(if close {
            "Connection: close\r\n\r\n"
        } else {
            "Connection: keep-alive\r\n\r\n"
        });
        stream.write_all(head.as_bytes())?;
        stream.write_all(self.body.as_bytes())?;
        stream.flush()
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

/// Why a request could not be read: the status to answer with, or none
/// when the connection just ended.
struct Refused {
    status: Option<u16>,
    message: &'static str,
}

impl Refused {
    fn with(status: u16, message: &'static str) -> Refused {
        Refused {
            status: Some(status),
            message,
        }
    }

    fn gone() -> Refused {
        Refused {
            status: None,
            message: "",
        }
    }
}

impl From<io::Error> for Refused {
    fn from(e: io::Error) -> Refused {
        match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                Refused::with(408, "the request took too long")
            }
            _ => Refused::gone(),
        }
    }
}

/// Serve one connection until it closes, times out or sends something it
/// cannot be answered on.
fn connection(stream: TcpStream, server: &Server) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = stream.set_nodelay(true);
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut write_half = stream;
    let mut reader = BufReader::new(read_half);
    loop {
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let request = match read_request(&mut reader, &mut write_half, deadline, server.max_body) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(refused) => {
                if let Some(status) = refused.status {
                    let response = Response::error(status, refused.message, server.app);
                    let _ = response.write(&mut write_half, true, None);
                }
                return;
            }
        };
        let (response, origin) = respond(&request, server);
        let close = request.close;
        if response.write(&mut write_half, close, origin).is_err() || close {
            return;
        }
    }
}

/// Make reads give up at `deadline`.
fn arm(reader: &BufReader<TcpStream>, deadline: Instant) -> Result<(), Refused> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Refused::with(408, "the request took too long"));
    }
    reader.get_ref().set_read_timeout(Some(left))?;
    Ok(())
}

/// Read a line (up to and with its `\n`) into `line`, counting it against
/// `budget`. `Ok(false)` at the end of the input.
fn read_line(
    reader: &mut BufReader<TcpStream>,
    line: &mut Vec<u8>,
    budget: &mut usize,
    deadline: Instant,
    too_long: Refused,
) -> Result<bool, Refused> {
    line.clear();
    loop {
        arm(reader, deadline)?;
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        if chunk.is_empty() {
            return if line.is_empty() {
                Ok(false)
            } else {
                Err(Refused::gone())
            };
        }
        let end = chunk.iter().position(|&b| b == b'\n');
        let take = end.map_or(chunk.len(), |at| at + 1);
        if take > *budget {
            return Err(too_long);
        }
        *budget -= take;
        line.extend_from_slice(chunk.get(..take).unwrap_or(chunk));
        reader.consume(take);
        if end.is_some() {
            return Ok(true);
        }
    }
}

/// `line` without its line ending, as text.
fn text(line: &[u8]) -> Result<&str, Refused> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    std::str::from_utf8(line).map_err(|_| Refused::with(400, "the request head is not UTF-8"))
}

/// Read the next request on the connection; `None` when it closes between
/// requests.
fn read_request(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    deadline: Instant,
    max_body: usize,
) -> Result<Option<Request>, Refused> {
    let too_long = || Refused::with(431, "the request head is too large");
    let mut budget = MAX_HEAD_BYTES;
    let mut line = Vec::new();
    // A blank line or two before the request line is allowed.
    loop {
        if !read_line(reader, &mut line, &mut budget, deadline, too_long())? {
            return Ok(None);
        }
        if !text(&line)?.is_empty() {
            break;
        }
    }
    let request_line = text(&line)?.to_string();
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refused::with(400, "malformed request line"));
    };
    let http10 = match version {
        "HTTP/1.1" => false,
        "HTTP/1.0" => true,
        _ => return Err(Refused::with(505, "only HTTP/1.1 is supported")),
    };
    let mut headers = Vec::new();
    loop {
        if !read_line(reader, &mut line, &mut budget, deadline, too_long())? {
            return Err(Refused::gone());
        }
        let header = text(&line)?;
        if header.is_empty() {
            break;
        }
        if headers.len() == MAX_HEADERS {
            return Err(too_long());
        }
        let Some((name, value)) = header.split_once(':') else {
            return Err(Refused::with(400, "malformed header"));
        };
        if name.is_empty() || name.ends_with([' ', '\t']) {
            return Err(Refused::with(400, "malformed header"));
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method: method.to_string(),
        path: path.to_string(),
        query: query.to_string(),
        headers,
        body: Vec::new(),
        close: http10,
    };
    if let Some(connection) = request.header("connection") {
        let connection = connection.to_ascii_lowercase();
        if connection.split(',').any(|t| t.trim() == "close") {
            request.close = true;
        } else if connection.split(',').any(|t| t.trim() == "keep-alive") {
            request.close = false;
        }
    }
    let chunked = match request.header("transfer-encoding") {
        None => false,
        Some(te) if te.eq_ignore_ascii_case("chunked") => true,
        Some(_) => {
            return Err(Refused::with(
                501,
                "only chunked transfer encoding is supported",
            ));
        }
    };
    let length = match request.header("content-length") {
        // Both at once is how requests are smuggled past proxies.
        Some(_) if chunked => {
            return Err(Refused::with(
                400,
                "both Content-Length and Transfer-Encoding",
            ));
        }
        Some(n) => Some(
            n.parse::<usize>()
                .map_err(|_| Refused::with(400, "bad Content-Length"))?,
        ),
        None => None,
    };
    let too_large = || Refused::with(413, "the request body is larger than this server takes");
    if length.is_some_and(|n| n > max_body) {
        return Err(too_large());
    }
    let expects = request
        .header("expect")
        .is_some_and(|e| e.eq_ignore_ascii_case("100-continue"));
    if expects && (chunked || length.is_some_and(|n| n > 0)) {
        writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    if let Some(length) = length {
        request.body = read_exactly(reader, length, deadline)?;
    } else if chunked {
        loop {
            let mut size_budget = 1024;
            if !read_line(reader, &mut line, &mut size_budget, deadline, too_long())? {
                return Err(Refused::gone());
            }
            let size = text(&line)?;
            let size = size.split(';').next().unwrap_or("").trim();
            let size = usize::from_str_radix(size, 16)
                .map_err(|_| Refused::with(400, "bad chunk size"))?;
            if size == 0 {
                // Trailers, up to the blank line.
                loop {
                    if !read_line(reader, &mut line, &mut budget, deadline, too_long())? {
                        return Err(Refused::gone());
                    }
                    if text(&line)?.is_empty() {
                        break;
                    }
                }
                break;
            }
            if request.body.len().saturating_add(size) > max_body {
                return Err(too_large());
            }
            let chunk = read_exactly(reader, size, deadline)?;
            request.body.extend_from_slice(&chunk);
            let mut crlf_budget = 2;
            if !read_line(reader, &mut line, &mut crlf_budget, deadline, too_long())?
                || !text(&line)?.is_empty()
            {
                return Err(Refused::with(400, "bad chunk"));
            }
        }
    }
    Ok(Some(request))
}

/// Read exactly `n` bytes.
fn read_exactly(
    reader: &mut BufReader<TcpStream>,
    n: usize,
    deadline: Instant,
) -> Result<Vec<u8>, Refused> {
    let mut body = Vec::with_capacity(n.min(1 << 20));
    let mut buf = [0u8; 16 << 10];
    while body.len() < n {
        arm(reader, deadline)?;
        let want = (n - body.len()).min(buf.len());
        let read = match reader.read(buf.get_mut(..want).unwrap_or(&mut [])) {
            Ok(0) => return Err(Refused::gone()),
            Ok(read) => read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        body.extend_from_slice(buf.get(..read).unwrap_or(&[]));
    }
    Ok(body)
}

/// Whether `host` (a `Host` header, or the host of an origin) names this
/// machine's loopback interface, with or without a port.
fn is_loopback_host(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':')
            .filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit()))
            .map_or(host.as_str(), |(name, _)| name)
    };
    matches!(name, "localhost" | "127.0.0.1" | "::1") || name.ends_with(".localhost")
}

/// Whether a browser `origin` may use the server: one served from this
/// machine (`http://localhost:6274`, the MCP Inspector, say).
fn origin_allowed(origin: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && !rest.contains('/')
        && is_loopback_host(rest)
}

/// The response to `request`, and the origin to allow in it.
fn respond<'r>(request: &'r Request, server: &Server) -> (Response, Option<&'r str>) {
    let app = server.app;
    let origin = request.header("origin");
    if let Some(origin) = origin
        && !origin_allowed(origin)
    {
        return (
            Response::error(403, "this Origin may not use the server", app),
            None,
        );
    }
    if server.loopback
        && let Some(host) = request.header("host")
        && !is_loopback_host(host)
    {
        return (
            Response::error(403, "this Host name is not served", app),
            None,
        );
    }
    if request.method == "OPTIONS" {
        // A CORS preflight (from an allowed origin, or none).
        let response = Response::json(204, String::new())
            .with("Access-Control-Allow-Methods", "POST, GET, OPTIONS")
            .with(
                "Access-Control-Allow-Headers",
                "Content-Type, Accept, MCP-Protocol-Version, Mcp-Session-Id, Last-Event-ID",
            )
            .with("Access-Control-Max-Age", "600");
        return (response, origin);
    }
    let response = match app {
        App::Mcp => mcp_response(request, server),
        App::Rest => rest_response(request, server),
    };
    (response, origin)
}

/// MCP's Streamable HTTP transport.
fn mcp_response(request: &Request, server: &Server) -> Response {
    let refuse = |status, message| Response::error(status, message, App::Mcp);
    if request.path != "/mcp" {
        return refuse(404, "not found: the MCP endpoint is /mcp");
    }
    if request.method != "POST" {
        // No server-to-client SSE stream, and no sessions to delete.
        return refuse(405, "POST JSON-RPC messages to /mcp").with("Allow", "POST, OPTIONS");
    }
    if request.content_type() != "application/json" {
        return refuse(415, "the body must be application/json");
    }
    if let Some(accept) = request.header("accept")
        && !accept.split(',').any(|t| {
            let t = t.split(';').next().unwrap_or("").trim();
            t.eq_ignore_ascii_case("application/json") || t == "*/*" || t == "application/*"
        })
    {
        return refuse(406, "the reply is application/json: Accept it");
    }
    if let Some(version) = request.header("mcp-protocol-version")
        && !mcp::supported(version)
    {
        return refuse(400, "unsupported MCP-Protocol-Version");
    }
    if request.body.iter().all(u8::is_ascii_whitespace) {
        return refuse(400, "the body must be a JSON-RPC message");
    }
    match mcp::handle_line(&request.body, &server.opts) {
        // Notifications and responses: accepted, nothing to say.
        None => Response::json(202, String::new()),
        Some(reply) if mcp::is_message_error(&reply) => Response::json(400, reply),
        Some(reply) => Response::json(200, reply),
    }
}

/// `domq serve`: `POST /TOOL`.
fn rest_response(request: &Request, server: &Server) -> Response {
    let refuse = |status, message: &str| Response::error(status, message, App::Rest);
    let name = request.path.trim_start_matches('/');
    if name.is_empty() {
        if request.method != "GET" {
            return refuse(405, "GET / lists the endpoints").with("Allow", "GET, OPTIONS");
        }
        let endpoints: Vec<String> = mcp::tool_names().map(|t| format!("POST /{t}")).collect();
        let mut out = json::Object::default();
        out.field("name", "\"domq\"")
            .field("version", &json::string(env!("CARGO_PKG_VERSION")))
            .field(
                "endpoints",
                &json::string_array(endpoints.iter().map(String::as_str)),
            )
            .field(
                "docs",
                "\"https://iamsaquib8.github.io/domq/docs/mcp.html\"",
            );
        return Response::json(200, out.finish());
    }
    let Some(schema) = mcp::tool_schema(name) else {
        return refuse(404, &format!("no endpoint /{name}: GET / lists them"));
    };
    if request.method != "POST" {
        return refuse(405, "POST the HTML or the arguments").with("Allow", "POST, OPTIONS");
    }
    let schema = json::parse(schema).unwrap_or(Value::Null);
    let mut members = match query_args(&request.query, &schema) {
        Ok(members) => members,
        Err(message) => return refuse(400, &message),
    };
    if request.content_type() == "application/json" {
        let body = String::from_utf8_lossy(&request.body);
        match json::parse(&body) {
            Ok(Value::Object(body)) => members.extend(body),
            Ok(_) => return refuse(400, "the JSON body must be an object of arguments"),
            Err(e) => return refuse(400, &format!("invalid JSON: {e}")),
        }
    } else if !request.body.is_empty() {
        // The HTML itself, in its charset (or detected).
        let charset = request
            .header("content-type")
            .and_then(|t| t.split(';').find_map(|p| p.trim().strip_prefix("charset=")))
            .map(|c| c.trim_matches('"'));
        let html = domq::decode_with(&request.body, charset).text;
        members.push(("html".to_string(), Value::String(html)));
    }
    match mcp::call_tool(name, &members, &server.opts) {
        None => refuse(404, &format!("no endpoint /{name}")),
        Some(result) if result.is_error => {
            refuse(400, result.texts.first().map_or("", String::as_str))
        }
        Some(result) => {
            let body = result.structured.unwrap_or_else(|| {
                let mut out = json::Object::default();
                out.field(
                    "text",
                    &json::string(result.texts.first().map_or("", String::as_str)),
                );
                out.finish()
            });
            Response::json(200, body)
        }
    }
}

/// The arguments in a query string, typed by the tool's input `schema`:
/// numbers for integers, `true`/`false` (or a bare `?main`) for booleans,
/// JSON for objects (`fields={"title":"h1"}`), text for the rest.
fn query_args(query: &str, schema: &Value) -> Result<Vec<(String, Value)>, String> {
    let mut members = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (key, value) = (percent_decode(key)?, percent_decode(value)?);
        let kind = schema
            .get("properties")
            .and_then(|p| p.get(&key))
            .and_then(|p| p.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("string");
        let typed = match kind {
            "integer" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                Value::Number(value)
            }
            "boolean" => match value.as_str() {
                "" | "true" | "1" | "yes" => Value::Bool(true),
                "false" | "0" | "no" => Value::Bool(false),
                _ => Value::String(value),
            },
            "object" => json::parse(&value)
                .map_err(|e| format!("query parameter `{key}` must be JSON: {e}"))?,
            _ => Value::String(value),
        };
        members.push((key, typed));
    }
    Ok(members)
}

/// `s` with `%XX` escapes and `+` decoded.
fn percent_decode(s: &str) -> Result<String, String> {
    let bad = || format!("bad percent-encoding in the query: {s:?}");
    let mut bytes = Vec::with_capacity(s.len());
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        rest = tail;
        match b {
            b'+' => bytes.push(b' '),
            b'%' => {
                let hex = rest.get(..2).ok_or_else(bad)?;
                let hex = std::str::from_utf8(hex).map_err(|_| bad())?;
                bytes.push(u8::from_str_radix(hex, 16).map_err(|_| bad())?);
                rest = rest.get(2..).unwrap_or(&[]);
            }
            b => bytes.push(b),
        }
    }
    String::from_utf8(bytes).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_origins() {
        for host in [
            "localhost",
            "localhost:8808",
            "127.0.0.1:1",
            "[::1]:80",
            "[::1]",
            "LOCALHOST",
            "app.localhost:3000",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in [
            "evil.example",
            "evil.example:8808",
            "127.0.0.2",
            "localhost.evil.example",
            "",
        ] {
            assert!(!is_loopback_host(host), "{host}");
        }
        assert!(origin_allowed("http://localhost:6274"));
        assert!(origin_allowed("https://127.0.0.1"));
        for origin in [
            "null",
            "http://evil.example",
            "http://localhost.evil.example",
            "file://",
            "http://localhost/x",
            "ftp://localhost",
        ] {
            assert!(!origin_allowed(origin), "{origin}");
        }
    }

    #[test]
    fn query_strings_are_typed_by_the_schema() {
        let schema = json::parse(
            r#"{"properties":{"main":{"type":"boolean"},"limit":{"type":"integer"},"fields":{"type":"object"},"selector":{"type":"string"}}}"#,
        )
        .unwrap();
        let args = query_args(
            "main&limit=5&selector=a%5Bhref%5D+b&fields=%7B%22t%22%3A%22h1%22%7D",
            &schema,
        )
        .unwrap();
        assert_eq!(
            Value::Object(args).to_json(),
            r#"{"main":true,"limit":5,"selector":"a[href] b","fields":{"t":"h1"}}"#
        );
        assert!(query_args("selector=%zz", &schema).is_err());
        assert!(query_args("fields=nope", &schema).is_err());
        // A number that is not one is left for the tool to refuse.
        let args = query_args("limit=lots&main=no", &schema).unwrap();
        assert_eq!(
            Value::Object(args).to_json(),
            r#"{"limit":"lots","main":false}"#
        );
    }
}
