//! `domq mcp`: a Model Context Protocol server over stdio (and, through
//! [`crate::http`], over Streamable HTTP).
//!
//! The tools work on HTML the agent passes in (the `html` argument) and never
//! touch the network, so every call is a pure function of its arguments:
//! read-only, idempotent and closed-world. Started with `--allow-read DIR`,
//! they also take the `path` of a file under DIR instead (see
//! [`crate::sandbox`]).
//!
//! Both protocol eras are served on the same stdin/stdout:
//!
//! * **Modern** (2026-07-28): every request names its protocol version in
//!   `params._meta`, there is no handshake, and `server/discover` describes
//!   the server. Results carry `resultType` and the server's identity.
//! * **Legacy** (2025-11-25 and earlier): the client opens with `initialize`.
//!   Requests without a version in `_meta` are served this way, also before
//!   (or without) `initialize` — the tools need no session state.
//!
//! Messages are one JSON-RPC object per line. Notifications get no reply,
//! and batches (a JSON array, allowed by 2025-03-26) get an array of replies.
//!
//! Limits ([`McpOptions`]) keep one page or one result from exhausting the
//! server or flooding the model's context: a page larger than
//! `--max-input-bytes` is refused, every page is parsed within a node and
//! depth budget, long results come in pages (`max_chars` and `offset`, or
//! `limit` and `cursor`), and a result larger than `--max-output-bytes` is
//! replaced by an error that asks for less.

use std::cell::{Cell, OnceCell};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

use domq::{Dom, NodeRef};

use crate::args::McpOptions;
use crate::cursor::{self, Cursor};
use crate::extract::{self, Field};
use crate::json::{self, Value};
use crate::lint::{self, Level};

/// The current protocol revision (per-request metadata, no handshake).
const MODERN: &str = "2026-07-28";
/// Handshake-based revisions, newest first.
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

// JSON-RPC and MCP error codes.
const PARSE_ERROR: i32 = -32700;
const INVALID_REQUEST: i32 = -32600;
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const UNSUPPORTED_VERSION: i32 = -32022;

/// How long clients may cache `server/discover` and `tools/list`: the tool
/// set only changes with the binary.
const TTL_MS: &str = "3600000";

/// The budget every page is parsed within, so that one hostile page cannot
/// exhaust the server: what is past it is left out of the tree, and the
/// result says so (see [`truncated_note`]). By default a million nodes
/// (about 50 MB of tree) and a depth of 512, where browsers stop too.
fn parse_options(opts: &McpOptions) -> domq::ParseOptions {
    domq::ParseOptions::new()
        .max_input_bytes(opts.max_input_bytes)
        .max_nodes(opts.max_nodes)
        .max_depth(opts.max_depth)
}

/// The largest JSON-RPC message read: room for a page of
/// `--max-input-bytes` with every character escaped (`\u003c` is six bytes
/// for one), and the other arguments.
pub fn max_message_bytes(opts: &McpOptions) -> usize {
    opts.max_input_bytes
        .saturating_mul(6)
        .saturating_add(1 << 20)
}

const INSTRUCTIONS: &str = "domq parses HTML that you pass in the `html` \
argument; it never fetches URLs, so get the page first (with a fetch tool, \
for example) and pass its HTML. To read a page, use `markdown` (main=true \
keeps just the article). To understand page structure, use `outline`; \
to find elements, use `select`; to pull structured fields, such as one \
object per product card or table row, use `extract`. `chunks` prepares \
Markdown for embeddings; `links`, `metadata` and `tables` read those \
parts of a page; `lint` checks HTML for accessibility and markup \
problems. Invalid selectors come back as errors that point at the problem. \
Long results come in pages: to continue, call again with the same arguments \
and `offset` set to the `next_offset` of the result (markdown, text) or \
`cursor` set to its `next_cursor` (the tools that return lists). A cursor \
belongs to the call that made it: pass it back with the same arguments.";

/// Serve requests from stdin until it closes.
pub fn serve(opts: &McpOptions) -> ExitCode {
    let mut input = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut line = Vec::new();
    let max = max_message_bytes(opts);
    loop {
        let reply = match read_message(&mut input, &mut line, max) {
            Ok(Message::End) => return ExitCode::SUCCESS,
            Ok(Message::Line) => handle_line(&line, opts),
            Ok(Message::TooLong) => Some(too_long(max)),
            Err(e) => {
                warn!("domq mcp: reading stdin: {e}");
                return ExitCode::FAILURE;
            }
        };
        let Some(reply) = reply else {
            continue;
        };
        if writeln!(stdout, "{reply}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            // The client went away.
            return ExitCode::SUCCESS;
        }
    }
}

/// What [`read_message`] read.
#[derive(Debug, PartialEq, Eq)]
enum Message {
    /// A line, in the buffer.
    Line,
    /// A line longer than the limit, skipped.
    TooLong,
    /// The end of the input.
    End,
}

/// Read the next line of `input` into `line`, holding at most `max` bytes
/// of it in memory: a longer line is read to its end, dropped and reported
/// as [`Message::TooLong`].
fn read_message(input: &mut impl BufRead, line: &mut Vec<u8>, max: usize) -> io::Result<Message> {
    line.clear();
    let (mut read, mut too_long) = (false, false);
    loop {
        let chunk = match input.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            return Ok(match (read, too_long) {
                (false, _) => Message::End,
                (true, false) => Message::Line,
                (true, true) => Message::TooLong,
            });
        }
        read = true;
        let newline = chunk.iter().position(|&b| b == b'\n');
        let part = newline.map_or(chunk, |at| chunk.split_at(at + 1).0);
        let taken = part.len();
        if !too_long && line.len() + taken > max {
            too_long = true;
            line.clear();
            line.shrink_to(64 << 10);
        }
        if !too_long {
            line.extend_from_slice(part);
        }
        input.consume(taken);
        if newline.is_some() {
            return Ok(if too_long {
                Message::TooLong
            } else {
                Message::Line
            });
        }
    }
}

/// The reply to a message longer than `max` bytes.
pub fn too_long(max: usize) -> String {
    error(
        "null",
        INVALID_REQUEST,
        &format!(
            "the message is larger than this server's limit of {max} bytes \
             (six times --max-input-bytes, plus 1 MiB)"
        ),
    )
}

/// The reply to one line of input, if it needs one.
pub fn handle_line(line: &[u8], opts: &McpOptions) -> Option<String> {
    let Ok(text) = std::str::from_utf8(line) else {
        return Some(error("null", PARSE_ERROR, "the message is not valid UTF-8"));
    };
    let text = text.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{feff}');
    if text.is_empty() {
        return None;
    }
    match json::parse(text) {
        Err(e) => Some(error("null", PARSE_ERROR, &format!("invalid JSON: {e}"))),
        Ok(Value::Array(items)) if items.is_empty() => {
            Some(error("null", INVALID_REQUEST, "empty batch"))
        }
        Ok(Value::Array(items)) => {
            let replies: Vec<String> = items.iter().filter_map(|m| handle(m, opts)).collect();
            (!replies.is_empty()).then(|| json::array(replies))
        }
        Ok(message) => handle(&message, opts),
    }
}

/// The reply to one message: `None` for notifications (and for responses,
/// which a client should not send).
fn handle(message: &Value, opts: &McpOptions) -> Option<String> {
    if !matches!(message, Value::Object(_)) {
        return Some(error("null", INVALID_REQUEST, "expected a JSON-RPC object"));
    }
    let method = message.get("method");
    let is_response = message.get("result").is_some() || message.get("error").is_some();
    let id = match message.get("id") {
        None if method.is_some() || is_response => return None,
        None => return Some(error("null", INVALID_REQUEST, "missing \"method\"")),
        Some(id @ (Value::String(_) | Value::Number(_))) => id.to_json(),
        Some(_) => {
            return Some(error(
                "null",
                INVALID_REQUEST,
                "\"id\" must be a string or a number",
            ));
        }
    };
    if method.is_none() && is_response {
        return None;
    }
    if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error(&id, INVALID_REQUEST, "\"jsonrpc\" must be \"2.0\""));
    }
    let Some(method) = method.and_then(Value::as_str) else {
        return Some(error(&id, INVALID_REQUEST, "\"method\" must be a string"));
    };
    let no_params = Value::Object(Vec::new());
    let params = match message.get("params") {
        None | Some(Value::Null) => &no_params,
        Some(params @ Value::Object(_)) => params,
        Some(_) => return Some(error(&id, INVALID_PARAMS, "\"params\" must be an object")),
    };
    Some(request(&id, method, params, opts))
}

/// The reply to a request with a valid envelope.
fn request(id: &str, method: &str, params: &Value, opts: &McpOptions) -> String {
    let meta = params.get("_meta");
    let modern = match meta.and_then(|m| m.get(VERSION_KEY)) {
        None if method == "server/discover" => {
            return error(
                id,
                INVALID_PARAMS,
                &format!("missing _meta \"{VERSION_KEY}\""),
            );
        }
        None => {
            if let Some(caps) = meta.and_then(|m| m.get(CAPABILITIES_KEY))
                && !matches!(caps, Value::Object(_))
            {
                return error(
                    id,
                    INVALID_PARAMS,
                    &format!("_meta \"{CAPABILITIES_KEY}\" must be an object"),
                );
            }
            false
        }
        Some(Value::String(version)) if !supported(version) => {
            let mut data = json::Object::default();
            data.field("supported", &supported_versions())
                .field("requested", &json::string(version));
            return error_with(
                id,
                UNSUPPORTED_VERSION,
                "Unsupported protocol version",
                Some(&data.finish()),
            );
        }
        Some(Value::String(version)) if version == MODERN => {
            match meta.and_then(|m| m.get(CAPABILITIES_KEY)) {
                None => {
                    return error(
                        id,
                        INVALID_PARAMS,
                        &format!("missing _meta \"{CAPABILITIES_KEY}\""),
                    );
                }
                Some(Value::Object(_)) => true,
                Some(_) => {
                    return error(
                        id,
                        INVALID_PARAMS,
                        &format!("_meta \"{CAPABILITIES_KEY}\" must be an object"),
                    );
                }
            }
        }
        Some(Value::String(_)) => {
            // A supported legacy version in _meta is served with legacy semantics.
            if let Some(caps) = meta.and_then(|m| m.get(CAPABILITIES_KEY))
                && !matches!(caps, Value::Object(_))
            {
                return error(
                    id,
                    INVALID_PARAMS,
                    &format!("_meta \"{CAPABILITIES_KEY}\" must be an object"),
                );
            }
            false
        }
        Some(_) => {
            return error(
                id,
                INVALID_PARAMS,
                &format!("_meta \"{VERSION_KEY}\" must be a string"),
            );
        }
    };
    match method {
        "initialize" if !modern => initialize(id, params, opts),
        "server/discover" => discover(id, opts),
        "ping" => success(id, modern, &[]),
        "tools/list" => tools_list(id, modern),
        "tools/call" => tools_call(id, modern, params, opts),
        _ => error(id, METHOD_NOT_FOUND, &format!("method not found: {method}")),
    }
}

/// Whether `version` is a protocol revision this server speaks.
pub fn supported(version: &str) -> bool {
    version == MODERN || LEGACY.contains(&version)
}

fn supported_versions() -> String {
    json::string_array(std::iter::once(MODERN).chain(LEGACY.iter().copied()))
}

fn server_info() -> String {
    let mut info = json::Object::default();
    info.field("name", "\"domq\"")
        .field("title", "\"domq\"")
        .field("version", &json::string(env!("CARGO_PKG_VERSION")))
        .field("websiteUrl", "\"https://github.com/iamsaquib8/domq\"");
    info.finish()
}

fn capabilities() -> &'static str {
    r#"{"tools":{}}"#
}

/// What the server tells the model about itself: [`INSTRUCTIONS`], and
/// whether it may pass a file's `path`.
fn instructions(opts: &McpOptions) -> String {
    if opts.allow_read.is_empty() {
        return INSTRUCTIONS.to_string();
    }
    format!(
        "{INSTRUCTIONS} This server can also read the page from a file: pass its `path` \
         (absolute, or relative to a directory the server allows) instead of `html`, \
         which saves sending the markup."
    )
}

/// Legacy `initialize`: answer with the client's revision if it is one we
/// know, else the newest legacy one.
fn initialize(id: &str, params: &Value, opts: &McpOptions) -> String {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    let version = requested
        .filter(|v| LEGACY.contains(v))
        .unwrap_or(LEGACY[0]);
    success(
        id,
        false,
        &[
            ("protocolVersion", json::string(version)),
            ("capabilities", capabilities().to_string()),
            ("serverInfo", server_info()),
            ("instructions", json::string(&instructions(opts))),
        ],
    )
}

fn discover(id: &str, opts: &McpOptions) -> String {
    success(
        id,
        true,
        &[
            ("supportedVersions", supported_versions()),
            ("capabilities", capabilities().to_string()),
            ("instructions", json::string(&instructions(opts))),
            ("ttlMs", TTL_MS.to_string()),
            ("cacheScope", "\"public\"".to_string()),
        ],
    )
}

fn tools_list(id: &str, modern: bool) -> String {
    let tools = json::array(TOOLS.iter().map(Tool::definition));
    let mut fields = vec![("tools", tools)];
    if modern {
        fields.push(("ttlMs", TTL_MS.to_string()));
        fields.push(("cacheScope", "\"public\"".to_string()));
    }
    success(id, modern, &fields)
}

fn tools_call(id: &str, modern: bool, params: &Value, opts: &McpOptions) -> String {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return error(id, INVALID_PARAMS, "\"name\" must be a string");
    };
    let members = match params.get("arguments") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Object(members)) => &members[..],
        Some(_) => return error(id, INVALID_PARAMS, "\"arguments\" must be an object"),
    };
    let Some(result) = call_tool(name, members, opts) else {
        return error(id, INVALID_PARAMS, &format!("unknown tool: {name}"));
    };
    let mut fields = vec![(
        "content",
        json::array(result.texts.iter().map(|t| text_content(t))),
    )];
    if let Some(structured) = result.structured {
        fields.push(("structuredContent", structured));
    }
    fields.push(("isError", result.is_error.to_string()));
    let response = success(id, modern, &fields);
    if response.len() > opts.max_output_bytes {
        let result = too_large(response.len(), opts);
        return success(
            id,
            modern,
            &[
                (
                    "content",
                    json::array(result.texts.iter().map(|t| text_content(t))),
                ),
                ("isError", "true".to_string()),
            ],
        );
    }
    response
}

/// What a tool call gives: the text blocks for the model, the JSON result,
/// and whether it is an error.
pub struct ToolResult {
    pub texts: Vec<String>,
    pub structured: Option<String>,
    pub is_error: bool,
}

/// Call the tool `name` with `members` as its arguments, on a server
/// started with `opts`; `None` when there is no such tool. Shared by MCP
/// (`tools/call`) and `domq serve`.
pub fn call_tool(name: &str, members: &[(String, Value)], opts: &McpOptions) -> Option<ToolResult> {
    let tool = TOOLS.iter().find(|t| t.name == name)?;
    let args = Args {
        tool: tool.name,
        members,
        schema: json::parse(tool.input).unwrap_or(Value::Null),
        opts,
        file: OnceCell::new(),
        truncated: Cell::new(false),
    };
    let outcome = args.check_known(tool).and_then(|()| (tool.run)(&args));
    let (mut output, is_error) = match outcome {
        Ok(output) => (output, false),
        Err(message) => (Output::text(message), true),
    };
    let size = output.text.len() + output.structured.as_ref().map_or(0, String::len);
    if size > opts.max_output_bytes {
        return Some(too_large(size, opts));
    }
    let mut texts = vec![output.text];
    texts.extend(output.note);
    if args.truncated.get() && !is_error {
        // Said twice: in words for the model, as a field for programs.
        texts.push(truncated_note(opts));
        output.structured = output
            .structured
            .map(|s| with_field(s, "input_truncated", "true"));
    }
    Some(ToolResult {
        texts,
        structured: output.structured,
        is_error,
    })
}

/// The names of the tools.
pub fn tool_names() -> impl Iterator<Item = &'static str> {
    TOOLS.iter().map(|t| t.name)
}

/// The input JSON Schema of the tool `name`.
pub fn tool_schema(name: &str) -> Option<&'static str> {
    TOOLS.iter().find(|t| t.name == name).map(|t| t.input)
}

/// A JSON-RPC error reply to a message that could not be read as a request
/// (so it has no id): an Invalid Request.
pub fn invalid_request(message: &str) -> String {
    error("null", INVALID_REQUEST, message)
}

/// Whether `reply` is an error about the message as a whole (invalid JSON,
/// not a request), rather than a reply to a request in it.
pub fn is_message_error(reply: &str) -> bool {
    reply.starts_with(r#"{"jsonrpc":"2.0","id":null,"error":"#)
}

/// The tool error that replaces a result of `size` bytes, over
/// `--max-output-bytes`.
fn too_large(size: usize, opts: &McpOptions) -> ToolResult {
    let message = format!(
        "The result is {size} bytes, over this server's limit of {} bytes \
         (--max-output-bytes). Ask for less: a narrower selector, a smaller limit or \
         max_chars, or one page at a time with cursor or offset.",
        opts.max_output_bytes
    );
    ToolResult {
        texts: vec![message],
        structured: None,
        is_error: true,
    }
}

/// A `text` content block.
fn text_content(text: &str) -> String {
    let mut block = json::Object::default();
    block
        .field("type", "\"text\"")
        .field("text", &json::string(text));
    block.finish()
}

/// What a result built from a page over the parse budget adds, for the
/// model.
fn truncated_note(opts: &McpOptions) -> String {
    format!(
        "Note: this page is over domq's parse budget ({} nodes, elements nested {} deep), \
         so this result covers only the part of it that fits.",
        opts.max_nodes, opts.max_depth
    )
}

/// The JSON object `object` with `key: value` added at the end.
fn with_field(object: String, key: &str, value: &str) -> String {
    match object.strip_suffix('}') {
        Some("{") => format!("{{{}:{value}}}", json::string(key)),
        Some(body) => format!("{body},{}:{value}}}", json::string(key)),
        None => object,
    }
}

/// A result response. Modern results also carry `resultType` and the
/// server's identity in `_meta`.
fn success(id: &str, modern: bool, fields: &[(&str, String)]) -> String {
    let mut result = json::Object::default();
    if modern {
        result.field("resultType", "\"complete\"");
    }
    for (key, value) in fields {
        result.field(key, value);
    }
    if modern {
        let mut meta = json::Object::default();
        meta.field("io.modelcontextprotocol/serverInfo", &server_info());
        result.field("_meta", &meta.finish());
    }
    let mut response = json::Object::default();
    response
        .field("jsonrpc", "\"2.0\"")
        .field("id", id)
        .field("result", &result.finish());
    response.finish()
}

fn error(id: &str, code: i32, message: &str) -> String {
    error_with(id, code, message, None)
}

fn error_with(id: &str, code: i32, message: &str, data: Option<&str>) -> String {
    let mut err = json::Object::default();
    err.field("code", &code.to_string())
        .field("message", &json::string(message));
    if let Some(data) = data {
        err.field("data", data);
    }
    let mut response = json::Object::default();
    response
        .field("jsonrpc", "\"2.0\"")
        .field("id", id)
        .field("error", &err.finish());
    response.finish()
}

/// What a tool returns: text for the model and, for JSON results, the same
/// value as `structuredContent`; and a note for the model, when there is
/// more to read.
struct Output {
    text: String,
    structured: Option<String>,
    note: Option<String>,
}

impl Output {
    fn text(text: String) -> Output {
        Output {
            text,
            structured: None,
            note: None,
        }
    }

    /// A JSON result, also sent as text for clients that only read text.
    fn json(value: String) -> Output {
        Output {
            text: value.clone(),
            structured: Some(value),
            note: None,
        }
    }
}

/// One page of a list of `total` items: those from `start` to `end`.
struct Window {
    start: usize,
    end: usize,
    total: usize,
    /// The cursor of the next page, if there is one: opaque, and bound to
    /// the call that made it.
    next_cursor: Option<String>,
}

impl Window {
    /// Whether there is a next page.
    fn has_next(&self) -> bool {
        self.next_cursor.is_some()
    }

    /// The page of `items`.
    fn of<'i, T>(&self, items: &'i [T]) -> &'i [T] {
        items.get(self.start..self.end).unwrap_or(&[])
    }

    /// Add `count` (all the items) and `next_cursor` (where the next page
    /// starts, or null) to `out`.
    fn fields(&self, out: &mut json::Object) {
        let next = self
            .next_cursor
            .as_deref()
            .map_or_else(|| "null".to_string(), json::string);
        out.field("count", &self.total.to_string())
            .field("next_cursor", &next);
    }

    /// The note that tells the model how to get the next page of `tool`'s
    /// `items`, if there is one.
    fn note(&self, tool: &str, items: &str) -> Option<String> {
        let next = self.next_cursor.as_deref()?;
        Some(format!(
            "[{items} {} to {} of {}. For more, call {tool} again with cursor \"{next}\" \
             and the same other arguments.]",
            self.start + 1,
            self.end,
            self.total
        ))
    }
}

/// A tool call's arguments, read with type checks. Input mistakes are tool
/// errors (not protocol errors), so the model sees them and can retry.
struct Args<'a> {
    /// The name of the tool being called: part of what a cursor belongs
    /// to.
    tool: &'static str,
    members: &'a [(String, Value)],
    /// The tool's input schema: the arguments it takes, with the defaults
    /// and ranges of the numbers.
    schema: Value,
    opts: &'a McpOptions,
    /// The page read from the `path` argument, once read.
    file: OnceCell<String>,
    /// A page parsed for this call was over the parse budget.
    truncated: Cell<bool>,
}

impl Args<'_> {
    /// `html` parsed within the parse budget.
    fn parse(&self, html: &str) -> Dom {
        let dom = domq::parse_with(html, &parse_options(self.opts));
        if dom.truncated() {
            self.truncated.set(true);
        }
        dom
    }

    /// The page: the `html` argument, or the file the `path` argument names
    /// (read once). Refused when it is over `--max-input-bytes`.
    fn html(&self) -> Result<&str, String> {
        let html = match (self.str("html")?, self.str("path")?) {
            (Some(_), Some(_)) => return Err("give `html` or `path`, not both".to_string()),
            (None, None) if self.opts.allow_read.is_empty() => {
                return Err("missing required argument `html`".to_string());
            }
            (None, None) => return Err("missing required argument `html` (or `path`)".to_string()),
            (None, Some(path)) => {
                if let Some(page) = self.file.get() {
                    return Ok(page);
                }
                let page =
                    crate::sandbox::read(&self.opts.allow_read, path, self.opts.max_input_bytes)?;
                return Ok(self.file.get_or_init(|| page));
            }
            (Some(html), None) => html,
        };
        if html.len() > self.opts.max_input_bytes {
            return Err(format!(
                "the page is {} bytes, over this server's limit of {} bytes (--max-input-bytes)",
                html.len(),
                self.opts.max_input_bytes
            ));
        }
        Ok(html)
    }

    /// The `html` argument, parsed.
    fn parse_html(&self) -> Result<Dom, String> {
        Ok(self.parse(self.html()?))
    }

    /// The page of a list of `total` items that the `limit` and `cursor`
    /// arguments ask for. The cursor is where the page starts; it is opaque
    /// to the model, which passes back the `next_cursor` it was given.
    ///
    /// A cursor belongs to the call that made it: one from another tool,
    /// another page or another set of arguments is refused, so a list
    /// cannot be walked with a cursor that was made for another one.
    fn window(&self, total: usize) -> Result<Window, String> {
        let limit = self.int("limit")?;
        let checksum = cursor::checksum(self.tool, &self.schema, self.members, self.html()?);
        let start = match self.str("cursor")? {
            None => 0,
            Some(text) => {
                let cursor = Cursor::decode(text.trim())
                    .filter(|cursor| cursor.checksum == checksum)
                    .filter(|cursor| cursor.start <= total)
                    .ok_or_else(|| {
                        format!(
                            "invalid cursor {text:?}: it does not belong to this call. Pass back \
                             the next_cursor of the previous result, with the same arguments \
                             (only `limit` may change)."
                        )
                    })?;
                cursor.start
            }
        };
        let end = start.saturating_add(limit).min(total);
        let next_cursor = (end < total).then(|| {
            Cursor {
                start: end,
                checksum,
            }
            .encode()
        });
        Ok(Window {
            start,
            end,
            total,
            next_cursor,
        })
    }

    /// The argument `key`; `null` counts as absent.
    fn get(&self, key: &str) -> Option<&Value> {
        self.members
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .filter(|v| **v != Value::Null)
    }

    /// Reject arguments the tool's input schema does not list.
    fn check_known(&self, tool: &Tool) -> Result<(), String> {
        let known = self.schema.get("properties");
        match self
            .members
            .iter()
            .find(|(k, _)| known.and_then(|p| p.get(k)).is_none())
        {
            Some((key, _)) => Err(format!(
                "unknown argument `{key}` for {}; expected: {}",
                tool.name,
                match known {
                    Some(Value::Object(props)) => props
                        .iter()
                        .map(|(k, _)| k.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => String::new(),
                }
            )),
            None => Ok(()),
        }
    }

    fn str(&self, key: &str) -> Result<Option<&str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(format!("`{key}` must be a string")),
        }
    }

    /// A list of strings; absent is empty.
    fn strings(&self, key: &str) -> Result<Vec<String>, String> {
        match self.get(key) {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| match item {
                    Value::String(s) => Ok(s.clone()),
                    _ => Err(format!("`{key}` must be a list of strings")),
                })
                .collect(),
            Some(_) => Err(format!("`{key}` must be a list of strings")),
        }
    }

    fn required_str(&self, key: &str) -> Result<&str, String> {
        self.str(key)?
            .ok_or_else(|| format!("missing required argument `{key}`"))
    }

    fn base_url(&self) -> Result<Option<&str>, String> {
        let Some(url) = self.str("base_url")? else {
            return Ok(None);
        };
        if !crate::args::is_absolute_url(url) {
            return Err("`base_url` must be an absolute URL (scheme://…)".into());
        }
        Ok(Some(url))
    }

    /// A selector argument; blank counts as absent.
    fn selector(&self, key: &str) -> Result<Option<&str>, String> {
        Ok(self.str(key)?.filter(|s| !s.trim().is_empty()))
    }

    fn flag(&self, key: &str) -> Result<bool, String> {
        match self.get(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(format!("`{key}` must be true or false")),
        }
    }

    /// An integer argument, with its default and range from the schema.
    fn int(&self, key: &str) -> Result<usize, String> {
        let spec = self.schema.get("properties").and_then(|p| p.get(key));
        let number = |k: &str| match spec.and_then(|s| s.get(k)) {
            Some(Value::Number(n)) => n.parse::<usize>().ok(),
            _ => None,
        };
        let (min, max) = (
            number("minimum").unwrap_or(0),
            number("maximum").unwrap_or(usize::MAX),
        );
        let default = number("default").unwrap_or(min);
        let bad = || format!("`{key}` must be an integer from {min} to {max}");
        match self.get(key) {
            None => Ok(default),
            Some(Value::Number(n)) => {
                let n = n.parse::<u64>().ok().or_else(|| {
                    // `2000.0` or `2e3` from a model that writes floats.
                    n.parse::<f64>()
                        .ok()
                        .filter(|f| f.fract() == 0.0 && (0.0..=1e15).contains(f))
                        .map(|f| f as u64)
                });
                n.and_then(|n| usize::try_from(n).ok())
                    .filter(|n| (min..=max).contains(n))
                    .ok_or_else(bad)
            }
            Some(_) => Err(bad()),
        }
    }
}

/// One tool: its listing and its implementation.
struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    /// The input JSON Schema; its `properties` are the accepted arguments.
    input: &'static str,
    output: Option<&'static str>,
    run: fn(&Args<'_>) -> Result<Output, String>,
}

impl Tool {
    fn definition(&self) -> String {
        let mut def = json::Object::default();
        def.field("name", &json::string(self.name))
            .field("title", &json::string(self.title))
            .field("description", &json::string(self.description))
            .field("inputSchema", self.input);
        if let Some(output) = self.output {
            // Any result may also say that the page was over the parse budget.
            let output = output.replacen(
                r#""properties":{"#,
                r#""properties":{"input_truncated":{"type":"boolean","description":"Present (true) when the page was over the server's parse budget, so the result covers only the part of it that fits."},"#,
                1,
            );
            def.field("outputSchema", &output);
        }
        def.field(
            "annotations",
            r#"{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}"#,
        );
        def.finish()
    }
}

// Argument schemas shared by several tools.
macro_rules! html_arg {
    () => {
        concat!(
            r#""html":{"type":"string","description":"The HTML document or fragment. Any quality: broken markup is repaired, never rejected. Required, unless `path` is given."},"#,
            r#""path":{"type":"string","description":"Instead of `html`: the file to read the page from, absolute or relative to a directory the server allows. Only when the server runs with --allow-read; '..' and symlinks out of those directories are refused."}"#
        )
    };
}
macro_rules! selector_arg {
    () => {
        r#""selector":{"type":"string","description":"CSS selector. When given, only the elements it matches are used."}"#
    };
}
macro_rules! main_arg {
    () => {
        r#""main":{"type":"boolean","default":false,"description":"First keep only the main content: the article, without navigation, sidebars and footer."}"#
    };
}
macro_rules! base_arg {
    () => {
        r#""base_url":{"type":"string","description":"The page's URL. Relative links are resolved against it (and against the page's <base href>)."}"#
    };
}
macro_rules! markdown_options_args {
    () => {
        concat!(
            r#""links":{"type":"string","enum":["inline","reference","footer"],"default":"inline","description":"Link formatting style: 'inline' ([text](url)), 'reference' ([text][1]), or 'footer' (summary list at end of document). Ignored by `chunks`, which always writes links inline so each chunk stands alone."},"#,
            r#""images":{"type":"string","enum":["keep","alt","drop"],"description":"Image formatting style: 'keep' (![alt](url)), 'alt' (only alt text), or 'drop' (omit images). Defaults to 'keep' under preset='default' and 'alt' under preset='llm'."},"#,
            r#""drop_data_uris":{"type":"boolean","description":"Strip data: URIs in links and images to reduce token usage. Defaults to false under preset='default' and true under preset='llm'."},"#,
            r#""skip_tags":{"type":"array","items":{"type":"string"},"description":"Tag names of elements to leave out, with their content (say nav, aside, footer, figure)."},"#,
            r#""keep_tags":{"type":"array","items":{"type":"string"},"description":"Tag names of elements to keep as raw HTML (say sup, sub, kbd), which Markdown passes through."},"#,
            r#""preset":{"type":"string","enum":["default","llm"],"default":"default","description":"'llm': Markdown for a prompt. Drops empty, in-page and redundant links (text = URL), heading permalinks, tracking parameters (utm_*, gclid, fbclid, ...), SVG images and data: URIs, and writes images as their alt text. links, images and drop_data_uris, when given, apply on top."}"#
        )
    };
}

macro_rules! estimated_tokens_schema {
    () => {
        r#""estimated_tokens":{"type":"integer","description":"About how many tokens it takes: a heuristic (about 4 characters a token for ASCII, 3 for other scripts, 1 per CJK character), not a tokenizer count."}"#
    };
}
// `limit` and `cursor`, for a tool that returns a list of `$items`; and what
// its result says about the page.
macro_rules! page_args {
    ($items:literal, $default:literal, $max:literal) => {
        concat!(
            r#""limit":{"type":"integer","minimum":1,"maximum":"#,
            $max,
            r#","default":"#,
            $default,
            r#","description":"Return at most this many "#,
            $items,
            r#"; count still reports how many there are in all."},"#,
            r#""cursor":{"type":"string","description":"Continue a long result: the next_cursor of the previous call, with the same other arguments. A cursor belongs to the call that made it: one from another tool, another page or another set of arguments is refused."}"#
        )
    };
}
macro_rules! page_schema {
    () => {
        r#""count":{"type":"integer","description":"How many there are in all."},"next_cursor":{"type":["string","null"],"description":"Pass it as cursor to get the next page, with the same other arguments; null on the last one."}"#
    };
}
// `max_chars` and `offset`, for `markdown` and `text`; and what the result
// says about the part.
macro_rules! text_page_args {
    () => {
        concat!(
            r#""max_chars":{"type":"integer","minimum":0,"default":40000,"description":"Return at most this many characters (0 = no limit), ending at a line break where there is one near; truncated and next_offset say whether there is more."},"#,
            r#""offset":{"type":"integer","minimum":0,"default":0,"description":"Start at this character: the next_offset of the previous call, with the same other arguments."}"#
        )
    };
}
macro_rules! text_page_schema {
    () => {
        r#""truncated":{"type":"boolean","description":"Whether there is more after this part."},"next_offset":{"type":["integer","null"],"description":"Pass it as offset to get the next part; null on the last one."},"total_chars":{"type":"integer","description":"The length of the whole result, in characters."}"#
    };
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "markdown",
        title: "HTML to Markdown",
        description: "Convert the page, or each element matching `selector`, to clean \
            CommonMark/GFM Markdown: headings, lists, links, tables, code blocks. The \
            best way to read a page; set main=true for articles and docs. Long \
            Markdown comes in parts of max_chars characters: continue from \
            next_offset.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            ",",
            selector_arg!(),
            ",",
            main_arg!(),
            ",",
            base_arg!(),
            ",",
            markdown_options_args!(),
            r#","frontmatter":{"type":"boolean","default":false,"description":"Start the Markdown with the page's metadata as YAML frontmatter: title, canonical, author, published, description, lang, site_name, image, keywords and word_count. Read from the whole page, whatever selector and main pick."},"#,
            text_page_args!(),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"markdown":{"type":"string"},"#,
            estimated_tokens_schema!(),
            ",",
            text_page_schema!(),
            r#"},"required":["markdown","estimated_tokens","truncated","next_offset","total_chars"]}"#
        )),
        run: markdown,
    },
    Tool {
        name: "text",
        title: "HTML to text",
        description: "Readable text of the page, or of each element matching `selector` \
            (separated by blank lines): no tags, scripts or styles, with block \
            structure kept as line breaks. Long text comes in parts of max_chars \
            characters: continue from next_offset.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            ",",
            selector_arg!(),
            ",",
            main_arg!(),
            ",",
            text_page_args!(),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"text":{"type":"string"},"#,
            estimated_tokens_schema!(),
            ",",
            text_page_schema!(),
            r#"},"required":["text","estimated_tokens","truncated","next_offset","total_chars"]}"#
        )),
        run: text,
    },
    Tool {
        name: "outline",
        title: "Page outline",
        description: "Semantic page outline of landmarks, headings, interactive controls \
            and forms, with synthesized unique selectors and accessible names. Returns \
            both a compact indented text outline and structured nodes, `limit` at a \
            time: continue from next_cursor.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            ",",
            selector_arg!(),
            ",",
            page_args!("outline items", 200, 5000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","outline":{"type":"array","items":{"type":"object","properties":{"ref":{"type":"integer"},"role":{"type":"string"},"name":{"type":["string","null"]},"level":{"type":["integer","null"]},"selector":{"type":"string"},"href":{"type":["string","null"]},"tag":{"type":"string"},"depth":{"type":"integer"},"source_range":{"type":["array","null"],"items":{"type":"integer"}}},"required":["ref","role","selector","tag","depth"]}}},"required":["count","next_cursor","outline"]}"#
        )),
        run: outline,
    },
    Tool {
        name: "select",
        title: "Select elements",
        description: "Find the elements matching a CSS selector. Returns how many \
            matched and, for each (up to `limit`, then continue from next_cursor), its \
            tag, attributes and readable text, plus its outer HTML with include_html. \
            Supports combinators, attribute operators, :nth-child(), :not(), :is(), \
            :has() and :contains(\"text\").",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","selector":{"type":"string","description":"CSS selector, e.g. \"article h2 > a[href]\"."},"#,
            page_args!("matches", 50, 1000),
            r#","include_html":{"type":"boolean","default":false,"description":"Also return each match's outer HTML."}"#,
            r#","max_chars":{"type":"integer","minimum":0,"default":1000,"description":"Cut each match's text and HTML to this many characters (0 = no limit)."}"#,
            r#"},"required":["selector"],"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","truncated":{"type":"boolean","description":"Whether there are matches after this page."},"matches":{"type":"array","items":{"type":"object","properties":{"tag":{"type":"string"},"attrs":{"type":"object","additionalProperties":{"type":"string"}},"text":{"type":"string"},"html":{"type":"string"}},"required":["tag","attrs","text"]}}},"required":["count","next_cursor","truncated","matches"]}"#
        )),
        run: select,
    },
    Tool {
        name: "extract",
        title: "Extract fields",
        description: "Extract named fields as JSON. Each field's spec is a CSS selector \
            (the text of its first match), selector@attr (that match's attribute), or \
            either with a trailing [] (every match, as an array); an empty selector \
            means the element itself. With `selector`, returns one object per matching \
            element (one per product card, row, ...), `limit` at a time; otherwise one \
            object for the page.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","fields":{"type":"object","additionalProperties":{"type":"string"},"minProperties":1,"description":"Field name to spec, e.g. {\"title\": \"h1\", \"url\": \"a@href\", \"tags\": \".tag[]\"}."}"#,
            r#","selector":{"type":"string","description":"CSS selector for the repeated items; each match gives one object, with the fields looked up inside it."}"#,
            ",",
            base_arg!(),
            ",",
            page_args!("objects", 100, 5000),
            r#"},"required":["fields"],"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","results":{"type":"array","items":{"type":"object"}}},"required":["count","next_cursor","results"]}"#
        )),
        run: extract_fields,
    },
    Tool {
        name: "chunks",
        title: "Markdown chunks",
        description: "Split the page's Markdown into chunks of at most max_chars \
            characters, for embeddings and RAG. Splits at blank lines (never inside a \
            code block) and starts sections at headings; each chunk carries the \
            headings it sits under. Returns `limit` chunks at a time: continue from \
            next_cursor.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","max_chars":{"type":"integer","minimum":1,"maximum":1000000,"default":2000,"description":"The largest chunk, in characters."}"#,
            ",",
            selector_arg!(),
            ",",
            main_arg!(),
            ",",
            base_arg!(),
            ",",
            markdown_options_args!(),
            ",",
            page_args!("chunks", 20, 1000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","chunks":{"type":"array","items":{"type":"object","properties":{"context":{"type":"string","description":"The heading path joined with \" > \"."},"heading_path":{"type":"array","items":{"type":"string"}},"markdown":{"type":"string"},"#,
            estimated_tokens_schema!(),
            r#"},"required":["context","heading_path","markdown","estimated_tokens"]}}},"required":["count","next_cursor","chunks"]}"#
        )),
        run: chunks,
    },
    Tool {
        name: "links",
        title: "List links",
        description: "List the page's links (<a href> and <area href>) with their \
            readable text, in document order, `limit` at a time: continue from \
            next_cursor. URLs are resolved against base_url and the page's <base href>. \
            Set region to keep only the content links, the pagination, the navigation, ...",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","selector":{"type":"string","description":"Only the links inside elements matching this CSS selector."}"#,
            r#","region":{"type":"string","enum":["content","navigation","header","footer","sidebar","pagination","other"],"description":"Only the links in this part of the page: content (the article, posts, results or products), navigation (menus, breadcrumbs), header, footer, sidebar, pagination (next, previous and numbered pages) or other (comments, ads, cookie notices)."}"#,
            ",",
            base_arg!(),
            ",",
            page_args!("links", 200, 5000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","links":{"type":"array","items":{"type":"object","properties":{"url":{"type":"string"},"text":{"type":"string"}},"required":["url","text"]}}},"required":["count","next_cursor","links"]}"#
        )),
        run: links,
    },
    Tool {
        name: "forms",
        title: "List forms",
        description: "List the page's forms, for filling one in with an HTTP client or a \
            browser: where each submits (action, resolved against base_url and the page's \
            <base href>; the page itself when it has none), method and enctype, its fields \
            (name, type, label, current value, required, disabled, readonly, checked for \
            checkboxes and radios, options for selects; hidden fields included) and its \
            submit buttons; `limit` forms at a time: continue from next_cursor.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","selector":{"type":"string","description":"Only the forms inside elements matching this CSS selector (or matching it)."}"#,
            ",",
            base_arg!(),
            ",",
            page_args!("forms", 20, 1000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","forms":{"type":"array","items":{"type":"object","properties":{"#,
            r#""action":{"type":"string"},"method":{"type":"string","enum":["get","post","dialog"]},"enctype":{"type":"string"},"id":{"type":["string","null"]},"name":{"type":["string","null"]},"#,
            r#""fields":{"type":"array","items":{"type":"object","properties":{"name":{"type":["string","null"]},"type":{"type":"string"},"label":{"type":["string","null"]},"value":{"type":"string"},"required":{"type":"boolean"},"disabled":{"type":"boolean"},"readonly":{"type":"boolean"},"checked":{"type":"boolean"},"options":{"type":"array","items":{"type":"object","properties":{"value":{"type":"string"},"label":{"type":"string"},"selected":{"type":"boolean"},"disabled":{"type":"boolean"}},"required":["value","label","selected","disabled"]}}},"required":["name","type","label","value","required","disabled","readonly"]}},"#,
            r#""submit_buttons":{"type":"array","items":{"type":"object","properties":{"name":{"type":["string","null"]},"value":{"type":["string","null"]},"label":{"type":"string"},"action":{"type":["string","null"]},"method":{"type":["string","null"]},"disabled":{"type":"boolean"}},"required":["name","value","label","action","method","disabled"]}}"#,
            r#"},"required":["action","method","enctype","id","name","fields","submit_buttons"]}}},"required":["count","next_cursor","forms"]}"#
        )),
        run: forms,
    },
    Tool {
        name: "metadata",
        title: "Page metadata",
        description: "The page's metadata: title, description, canonical URL, \
            language, site name, image, author, published date, keywords, OpenGraph \
            and Twitter tags, JSON-LD blocks and feeds.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            ",",
            base_arg!(),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(
            r#"{"type":"object","properties":{"title":{"type":["string","null"]},"description":{"type":["string","null"]},"canonical":{"type":["string","null"]},"lang":{"type":["string","null"]},"site_name":{"type":["string","null"]},"image":{"type":["string","null"]},"author":{"type":["string","null"]},"published":{"type":["string","null"]},"keywords":{"type":"array","items":{"type":"string"}},"og":{"type":"array","items":{"type":"array","items":{"type":"string"}}},"twitter":{"type":"array","items":{"type":"array","items":{"type":"string"}}},"json_ld":{"type":"array","items":{"type":"string"}},"feeds":{"type":"array","items":{"type":"string"}}}}"#,
        ),
        run: metadata,
    },
    Tool {
        name: "tables",
        title: "Read tables",
        description: "Read <table> elements as rows of cell text, with colspan and \
            rowspan expanded. All tables by default, or those matching `selector`; \
            `limit` tables at a time: continue from next_cursor.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","selector":{"type":"string","description":"CSS selector for the tables to read (default: table)."},"#,
            page_args!("tables", 20, 1000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"#,
            page_schema!(),
            r#","tables":{"type":"array","items":{"type":"object","properties":{"rows":{"type":"array","items":{"type":"array","items":{"type":"string"}}}},"required":["rows"]}}},"required":["count","next_cursor","tables"]}"#
        )),
        run: tables,
    },
    Tool {
        name: "lint",
        title: "Lint HTML",
        description: "Check HTML for accessibility and markup problems: images without \
            alt, empty links and buttons, unlabeled form controls and frames, a missing \
            lang or title, nested interactive elements, invalid ARIA roles and attributes, \
            duplicate ids, references to ids that do not exist, skipped heading levels, \
            obsolete elements, and unclosed or mis-nested tags. Each finding has a line, \
            column, level, rule and message; `limit` findings at a time: continue from \
            next_cursor. <!-- domq-disable-next-line RULE --> and \
            <!-- domq-disable RULE --> ... <!-- domq-enable --> comments suppress findings.",
        input: concat!(
            r#"{"type":"object","properties":{"#,
            html_arg!(),
            r#","include_notes":{"type":"boolean","default":false,"description":"Also report notes: valid HTML that may still be a mistake, such as omitted optional end tags, unknown entities, images without width and height, and buttons without a type in forms."},"#,
            page_args!("findings", 200, 5000),
            r#"},"additionalProperties":false}"#
        ),
        output: Some(concat!(
            r#"{"type":"object","properties":{"errors":{"type":"integer"},"warnings":{"type":"integer"},"notes":{"type":"integer"},"#,
            page_schema!(),
            r#","findings":{"type":"array","items":{"type":"object","properties":{"line":{"type":"integer"},"column":{"type":"integer"},"level":{"type":"string","enum":["error","warning","note"]},"rule":{"type":"string"},"message":{"type":"string"}},"required":["line","column","level","rule","message"]}}},"required":["errors","warnings","notes","count","next_cursor","findings"]}"#
        )),
        run: lint_html,
    },
];

/// The URL that `dom`'s relative URLs resolve against: [`Dom::base_url`],
/// the page's `<base href>` resolved against `page` (the `base_url`
/// argument). Without `page` it is the `<base href>` alone, when that is
/// absolute, as in `links`; a relative one has nothing to anchor to.
fn base(dom: &Dom, page: Option<&str>) -> Option<String> {
    dom.base_url(page)
        .filter(|base| page.is_some() || crate::args::is_absolute_url(base))
}

/// The parsed `html`: URLs made absolute when there is a base URL (see
/// [`base`]), then narrowed to the main content with `main`. Returns the DOM
/// and the effective base URL from before `main` narrowed it.
fn document_with_base(args: &Args<'_>) -> Result<(Dom, Option<String>), String> {
    let mut dom = args.parse_html()?;
    let page = args.base_url()?;
    let effective_base = base(&dom, page);
    if effective_base.is_some() {
        dom.absolutize_urls(page);
    }
    if args.flag("main")?
        && let Some(main) = dom.main_content().map(|m| m.to_html())
    {
        dom = args.parse(&main);
    }
    Ok((dom, effective_base))
}

fn document(args: &Args<'_>) -> Result<Dom, String> {
    Ok(document_with_base(args)?.0)
}

/// The elements matching the `selector` argument, or `None` without one.
fn selected<'d>(dom: &'d Dom, args: &Args<'_>) -> Result<Option<Vec<NodeRef<'d>>>, String> {
    match args.selector("selector")? {
        None => Ok(None),
        Some(s) => Ok(Some(dom.select(&crate::compile(s)?).collect())),
    }
}

const NO_MATCH: &str = "No elements match the selector.";

fn no_match() -> Output {
    Output::text(NO_MATCH.to_string())
}

/// The non-blank parts, separated by a blank line.
fn join_blocks(parts: impl Iterator<Item = String>) -> String {
    parts
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn parse_markdown_options(args: &Args<'_>) -> Result<domq::MarkdownOptions, String> {
    let mut opts = match args.str("preset")? {
        None | Some("default") => domq::MarkdownOptions::default(),
        Some("llm") => domq::MarkdownOptions::llm(),
        Some(other) => return Err(format!("unknown preset `{other}`; expected default or llm")),
    };
    if let Some(links) = args.str("links")? {
        opts.link_style = match links.to_ascii_lowercase().as_str() {
            "inline" => domq::LinkStyle::Inline,
            "reference" => domq::LinkStyle::Reference,
            "footer" => domq::LinkStyle::Footer,
            other => {
                return Err(format!(
                    "unknown links style `{other}`; expected inline, reference or footer"
                ));
            }
        };
    }
    if let Some(images) = args.str("images")? {
        opts.image_style = match images.to_ascii_lowercase().as_str() {
            "keep" => domq::ImageStyle::Keep,
            "alt" => domq::ImageStyle::AltOnly,
            "drop" => domq::ImageStyle::Drop,
            other => {
                return Err(format!(
                    "unknown images style `{other}`; expected keep, alt or drop"
                ));
            }
        };
    }
    if args.get("drop_data_uris").is_some() {
        opts.drop_data_uris = args.flag("drop_data_uris")?;
    }
    opts.skip_tags = args.strings("skip_tags")?;
    opts.keep_tags = args.strings("keep_tags")?;
    if let Some(base) = args.base_url()? {
        opts.base_url = Some(base.to_string());
    }
    Ok(opts)
}

/// The part of `text`, the whole result of `tool`, that the `max_chars` and
/// `offset` arguments ask for: as text for the model, with a note when there
/// is more, and in `structuredContent` under `key` with what the schema's
/// `text_page_schema` says about it.
fn text_part(args: &Args<'_>, tool: &str, key: &str, text: &str) -> Result<Output, String> {
    let max = args.int("max_chars")?;
    let offset = args.int("offset")?;
    let total = text.chars().count();
    if offset > total {
        return Err(format!(
            "`offset` {offset} is past the end: the {key} has {total} characters"
        ));
    }
    let (part, next) = text_window(text, offset, max);
    let next_offset = next.map_or_else(|| "null".to_string(), |n| n.to_string());
    let mut out = json::Object::default();
    out.field(key, &json::string(part))
        .field(
            "estimated_tokens",
            &domq::estimated_tokens(part).to_string(),
        )
        .field("truncated", &next.is_some().to_string())
        .field("next_offset", &next_offset)
        .field("total_chars", &total.to_string());
    let note = next.map(|next| {
        format!(
            "[Characters {offset} to {next} of {total}. For the rest, call {tool} again with \
             offset {next} and the same other arguments.]"
        )
    });
    Ok(Output {
        text: part.to_string(),
        structured: Some(out.finish()),
        note,
    })
}

/// The part of `text` from character `offset` on that fits in `max`
/// characters (0: no limit), and the offset after it when more remains. A
/// part that is cut ends after a line break, or else after a space, when
/// there is one in its second half, so that words and lines stay whole.
fn text_window(text: &str, offset: usize, max: usize) -> (&str, Option<usize>) {
    let start = text
        .char_indices()
        .nth(offset)
        .map_or(text.len(), |(at, _)| at);
    let rest = text.get(start..).unwrap_or("");
    let hard = match rest.char_indices().nth(max) {
        Some((at, _)) if max > 0 => at,
        _ => return (rest, None),
    };
    let window = rest.get(..hard).unwrap_or(rest);
    let end = ['\n', ' ']
        .into_iter()
        .find_map(|c| {
            let at = window.rfind(c)? + 1;
            (window.get(..at)?.chars().count() > max / 2).then_some(at)
        })
        .unwrap_or(hard);
    let part = window.get(..end).unwrap_or(window);
    (part, Some(offset + part.chars().count()))
}

fn markdown(args: &Args<'_>) -> Result<Output, String> {
    let (dom, effective_base) = document_with_base(args)?;
    let mut opts = parse_markdown_options(args)?;
    if opts.base_url.is_none() {
        opts.base_url = effective_base;
    }
    let with_frontmatter = |body: String| -> Result<String, String> {
        if args.flag("frontmatter")? {
            // The page's metadata, from before `main` narrowed it.
            let page = args.parse_html()?;
            let meta = crate::metadata(&page, base(&page, args.base_url()?).as_deref());
            Ok(meta.to_markdown_document(&body))
        } else {
            Ok(body)
        }
    };
    let markdown = match selected(&dom, args)? {
        None => dom.to_markdown_with(&opts),
        Some(m) if m.is_empty() => {
            // The output schema asks for a structured result here too.
            let markdown = with_frontmatter(String::new())?;
            return Ok(Output {
                text: NO_MATCH.to_string(),
                ..text_part(args, "markdown", "markdown", &markdown)?
            });
        }
        Some(m) => join_blocks(m.iter().map(|n| n.to_markdown_with(&opts))),
    };
    let markdown = with_frontmatter(markdown)?;
    // The Markdown as text, for the model; the same with its token estimate
    // as `structuredContent`.
    text_part(args, "markdown", "markdown", &markdown)
}

fn text(args: &Args<'_>) -> Result<Output, String> {
    let dom = document(args)?;
    let text = match selected(&dom, args)? {
        None => dom.to_text(),
        Some(m) if m.is_empty() => {
            return Ok(Output {
                text: NO_MATCH.to_string(),
                ..text_part(args, "text", "text", "")?
            });
        }
        Some(m) => join_blocks(m.iter().map(|n| n.to_text())),
    };
    text_part(args, "text", "text", &text)
}

fn outline(args: &Args<'_>) -> Result<Output, String> {
    let dom = args.parse_html()?;
    // Render the text from the renumbered nodes, so the refs the model reads
    // are the refs in `structuredContent`.
    let mut outline = match args.selector("selector")? {
        None => dom.outline(),
        Some(s) => crate::scoped_outline(&dom, &crate::compile(s)?),
    };
    let page = args.window(outline.len())?;
    outline.nodes.truncate(page.end);
    outline.nodes.drain(..page.start);
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field("outline", &outline.to_json());
    Ok(Output {
        text: outline.to_text(),
        structured: Some(out.finish()),
        note: page.note("outline", "Items"),
    })
}

/// `s` cut to `max` characters (0 = no limit), marked with `…` when cut.
fn cut(s: String, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) if max > 0 => format!("{}…", s.get(..at).unwrap_or(&s)),
        _ => s,
    }
}

fn select(args: &Args<'_>) -> Result<Output, String> {
    let selector = crate::compile(args.required_str("selector")?)?;
    let max_chars = args.int("max_chars")?;
    let include_html = args.flag("include_html")?;
    let dom = document(args)?;
    let matches: Vec<NodeRef<'_>> = dom.select(&selector).collect();
    let page = args.window(matches.len())?;
    let items = page.of(&matches).iter().map(|m| {
        let mut attrs = json::Object::default();
        let mut seen: Vec<&str> = Vec::new();
        for (name, value) in m.attributes() {
            // A repeated attribute counts once, as its first occurrence.
            if !seen.contains(&name) {
                seen.push(name);
                attrs.field(name, &json::string(value));
            }
        }
        let mut item = json::Object::default();
        item.field("tag", &json::opt_string(m.tag_name()))
            .field("attrs", &attrs.finish())
            .field("text", &json::string(&cut(m.to_text(), max_chars)));
        if include_html {
            item.field("html", &json::string(&cut(m.to_html(), max_chars)));
        }
        item.finish()
    });
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field("truncated", &page.has_next().to_string())
        .field("matches", &json::array(items));
    Ok(Output::json(out.finish()))
}

fn extract_fields(args: &Args<'_>) -> Result<Output, String> {
    let fields: Vec<Field> = match args.get("fields") {
        Some(Value::Object(members)) if !members.is_empty() => members
            .iter()
            .map(|(name, spec)| match spec {
                Value::String(spec) => Ok(Field::new(name, spec)),
                _ => Err(format!("field `{name}`: the spec must be a string")),
            })
            .collect::<Result<_, _>>()?,
        Some(Value::Object(_)) => return Err("`fields` needs at least one field".to_string()),
        Some(_) => return Err("`fields` must be an object of name to spec".to_string()),
        None => return Err("missing required argument `fields`".to_string()),
    };
    let compiled = extract::compile(&fields).map_err(|e| e.replacen("--extract ", "field ", 1))?;
    let dom = document(args)?;
    let results = match selected(&dom, args)? {
        None => vec![extract::object(&dom, &compiled, false).0],
        Some(scopes) => extract::scoped_objects(&dom, &scopes, &compiled, false).0,
    };
    let page = args.window(results.len())?;
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field("results", &json::array(page.of(&results).iter().cloned()));
    Ok(Output::json(out.finish()))
}

fn chunks(args: &Args<'_>) -> Result<Output, String> {
    let max_chars = args.int("max_chars")?;
    let (dom, effective_base) = document_with_base(args)?;
    let mut opts = parse_markdown_options(args)?;
    if opts.base_url.is_none() {
        opts.base_url = effective_base;
    }
    let chunks = match selected(&dom, args)? {
        None => dom.to_markdown_chunks_with(max_chars, &opts),
        Some(m) if m.is_empty() => return Ok(no_match()),
        Some(m) => m
            .iter()
            .flat_map(|n| n.to_markdown_chunks_with(max_chars, &opts))
            .collect(),
    };
    let page = args.window(chunks.len())?;
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field(
        "chunks",
        &json::array(page.of(&chunks).iter().map(crate::chunk_json)),
    );
    Ok(Output::json(out.finish()))
}

fn links(args: &Args<'_>) -> Result<Output, String> {
    let dom = args.parse_html()?;
    let inside = match args.selector("selector")? {
        Some(s) => Some(crate::inside_matches(&dom, &crate::compile(s)?)),
        None => None,
    };
    let all: Vec<domq::Link<'_>> = match args.str("region")? {
        Some(region) => {
            let region = region.to_ascii_lowercase();
            if !crate::args::REGIONS.contains(&region.as_str()) {
                return Err(format!(
                    "unknown region `{region}`; expected {}",
                    crate::args::REGIONS.join(", ")
                ));
            }
            dom.link_regions(args.base_url()?)
                .into_iter()
                .filter(|(_, r)| r.as_str() == region)
                .map(|(link, _)| link)
                .collect()
        }
        None => dom.links(args.base_url()?),
    };
    let links: Vec<domq::Link<'_>> = all
        .into_iter()
        .filter(|l| {
            inside
                .as_ref()
                .is_none_or(|marks| marks.get(l.node.id().index()).copied().unwrap_or(false))
        })
        .collect();
    let page = args.window(links.len())?;
    let items = page.of(&links).iter().map(|l| {
        let mut link = json::Object::default();
        link.field("url", &json::string(&l.url))
            .field("text", &json::string(&l.text));
        link.finish()
    });
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field("links", &json::array(items));
    Ok(Output::json(out.finish()))
}

fn forms(args: &Args<'_>) -> Result<Output, String> {
    let dom = args.parse_html()?;
    let inside = match args.selector("selector")? {
        Some(s) => Some(crate::inside_matches(&dom, &crate::compile(s)?)),
        None => None,
    };
    let forms: Vec<domq::Form<'_>> = dom
        .forms(args.base_url()?)
        .into_iter()
        .filter(|f| {
            inside
                .as_ref()
                .is_none_or(|marks| marks.get(f.node.id().index()).copied().unwrap_or(false))
        })
        .collect();
    let page = args.window(forms.len())?;
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field(
        "forms",
        &json::array(page.of(&forms).iter().map(crate::form_json)),
    );
    Ok(Output::json(out.finish()))
}

fn metadata(args: &Args<'_>) -> Result<Output, String> {
    let dom = args.parse_html()?;
    let base = base(&dom, args.base_url()?);
    Ok(Output::json(crate::meta_json(&dom, base.as_deref())))
}

fn tables(args: &Args<'_>) -> Result<Output, String> {
    let dom = args.parse_html()?;
    let tables = match selected(&dom, args)? {
        Some(m) if m.is_empty() => return Ok(no_match()),
        Some(m) => crate::matched_tables(&m),
        None => dom.select("table").collect(),
    };
    let tables: Vec<Vec<Vec<String>>> = tables
        .into_iter()
        .map(|t| t.table_rows())
        .filter(|rows| !rows.is_empty())
        .collect();
    let page = args.window(tables.len())?;
    let items = page.of(&tables).iter().map(|rows| {
        let rows = rows
            .iter()
            .map(|row| json::string_array(row.iter().map(String::as_str)));
        let mut table = json::Object::default();
        table.field("rows", &json::array(rows));
        table.finish()
    });
    let mut out = json::Object::default();
    page.fields(&mut out);
    out.field("tables", &json::array(items));
    Ok(Output::json(out.finish()))
}

fn lint_html(args: &Args<'_>) -> Result<Output, String> {
    let html = args.html()?;
    let findings = lint::check_dom(html, &args.parse(html));
    let include_notes = args.flag("include_notes")?;
    let count = |level| findings.iter().filter(|f| f.level == level).count();
    let listed: Vec<&lint::Finding> = findings
        .iter()
        .filter(|f| include_notes || f.level != Level::Note)
        .collect();
    let page = args.window(listed.len())?;
    let items = page.of(&listed).iter().map(|f| {
        let mut item = json::Object::default();
        item.field("line", &f.line.to_string())
            .field("column", &f.column.to_string())
            .field("level", &json::string(f.level.as_str()))
            .field("rule", &json::string(f.rule))
            .field("message", &json::string(&f.message));
        item.finish()
    });
    let mut out = json::Object::default();
    out.field("errors", &count(Level::Error).to_string())
        .field("warnings", &count(Level::Warning).to_string())
        .field("notes", &count(Level::Note).to_string());
    page.fields(&mut out);
    out.field("findings", &json::array(items));
    Ok(Output::json(out.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reply to one line, from a server with the default options.
    fn handle_line(line: &[u8]) -> Option<String> {
        super::handle_line(line, &McpOptions::default())
    }

    /// Send one message, parse the reply.
    fn send(message: &str) -> Value {
        let reply = handle_line(message.as_bytes()).expect("a reply");
        assert!(!reply.contains('\n'), "replies are one line: {reply}");
        json::parse(&reply).expect("the reply is JSON")
    }

    fn modern(id: u32, method: &str, params: &str) -> String {
        let meta = format!(
            r#""_meta":{{"{VERSION_KEY}":"{MODERN}","{CAPABILITIES_KEY}":{{}},"io.modelcontextprotocol/clientInfo":{{"name":"test","version":"1"}}}}"#
        );
        let params = if params.is_empty() {
            format!("{{{meta}}}")
        } else {
            format!("{{{params},{meta}}}")
        };
        format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#)
    }

    fn call(tool: &str, arguments: &str) -> Value {
        call_with(&McpOptions::default(), tool, arguments)
    }

    /// Call `tool` on a server started with `opts`.
    fn call_with(opts: &McpOptions, tool: &str, arguments: &str) -> Value {
        let message = modern(
            9,
            "tools/call",
            &format!(r#""name":"{tool}","arguments":{arguments}"#),
        );
        let reply = super::handle_line(message.as_bytes(), opts).expect("a reply");
        let reply = json::parse(&reply).expect("the reply is JSON");
        reply.get("result").cloned().expect("a result")
    }

    /// The text of every content block.
    fn texts_of(result: &Value) -> Vec<String> {
        match result.get("content") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|i| i.get("text").and_then(Value::as_str).map(String::from))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The `next_cursor` of a result.
    fn cursor_of(result: &Value) -> String {
        match field(result, "next_cursor") {
            Value::String(next) => next,
            other => panic!("no next_cursor: {}", other.to_json()),
        }
    }

    /// A field of the structured result.
    fn field(result: &Value, key: &str) -> Value {
        result
            .get("structuredContent")
            .and_then(|s| s.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn text_of(result: &Value) -> String {
        match result.get("content") {
            Some(Value::Array(items)) => items[0]
                .get("text")
                .and_then(Value::as_str)
                .unwrap()
                .to_string(),
            _ => panic!("no content: {result:?}"),
        }
    }

    fn is_error(result: &Value) -> bool {
        result.get("isError") == Some(&Value::Bool(true))
    }

    #[test]
    fn every_schema_is_valid_json() {
        for tool in TOOLS {
            let input = json::parse(tool.input).unwrap_or_else(|e| panic!("{}: {e}", tool.name));
            assert_eq!(input.get("type").and_then(Value::as_str), Some("object"));
            assert!(
                input
                    .get("properties")
                    .and_then(|p| p.get("html"))
                    .is_some()
            );
            if let Some(output) = tool.output {
                let output = json::parse(output).unwrap_or_else(|e| panic!("{}: {e}", tool.name));
                assert_eq!(output.get("type").and_then(Value::as_str), Some("object"));
            }
            assert!(json::parse(&tool.definition()).is_ok());
        }
    }

    #[test]
    fn discover() {
        let result = send(&modern(1, "server/discover", ""))
            .get("result")
            .cloned()
            .unwrap();
        assert_eq!(
            result.get("resultType").and_then(Value::as_str),
            Some("complete")
        );
        let versions = result.get("supportedVersions").unwrap().to_json();
        assert!(
            versions.starts_with(r#"["2026-07-28","2025-11-25""#),
            "{versions}"
        );
        assert_eq!(
            result.get("cacheScope").and_then(Value::as_str),
            Some("public")
        );
        let info = result
            .get("_meta")
            .and_then(|m| m.get("io.modelcontextprotocol/serverInfo"))
            .unwrap();
        assert_eq!(info.get("name").and_then(Value::as_str), Some("domq"));
    }

    #[test]
    fn version_errors() {
        let reply = send(
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
        );
        assert_eq!(reply.get("id"), Some(&Value::String("a".into())));
        let err = reply.get("error").unwrap();
        assert_eq!(err.get("code"), Some(&Value::Number("-32022".into())));
        assert_eq!(
            err.get("data")
                .and_then(|d| d.get("requested"))
                .and_then(Value::as_str),
            Some("1900-01-01")
        );

        let missing_caps = send(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
        );
        assert_eq!(
            missing_caps.get("error").and_then(|e| e.get("code")),
            Some(&Value::Number("-32602".into()))
        );

        let non_object_caps = send(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":"nope"}}}"#,
        );
        assert_eq!(
            non_object_caps.get("error").and_then(|e| e.get("code")),
            Some(&Value::Number("-32602".into()))
        );

        let non_object_legacy_caps = send(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2025-06-18","io.modelcontextprotocol/clientCapabilities":"nope"}}}"#,
        );
        assert_eq!(
            non_object_legacy_caps
                .get("error")
                .and_then(|e| e.get("code")),
            Some(&Value::Number("-32602".into()))
        );

        let discover_without_meta = send(r#"{"jsonrpc":"2.0","id":1,"method":"server/discover"}"#);
        assert!(discover_without_meta.get("error").is_some());
    }

    #[test]
    fn legacy_handshake() {
        let reply = send(
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"c","version":"1"}}}"#,
        );
        let result = reply.get("result").unwrap();
        assert_eq!(
            result.get("protocolVersion").and_then(Value::as_str),
            Some("2025-06-18")
        );
        assert!(result.get("resultType").is_none());
        assert!(
            result
                .get("capabilities")
                .and_then(|c| c.get("tools"))
                .is_some()
        );

        // A legacy initialize request carrying _meta is served with legacy semantics.
        let legacy_with_meta = send(
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"_meta":{"io.modelcontextprotocol/protocolVersion":"2025-06-18","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
        );
        let l_res = legacy_with_meta.get("result").unwrap();
        assert_eq!(
            l_res.get("protocolVersion").and_then(Value::as_str),
            Some("2025-06-18")
        );
        assert!(l_res.get("resultType").is_none());

        // A legacy request declaring a legacy version in _meta has no modern result fields.
        let legacy_tools = send(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2025-06-18","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
        );
        let t_res = legacy_tools.get("result").unwrap();
        assert!(t_res.get("resultType").is_none());
        assert!(t_res.get("_meta").is_none());
        assert!(t_res.get("tools").is_some());

        let newer = send(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2099-01-01"}}"#,
        );
        assert_eq!(
            newer
                .get("result")
                .and_then(|r| r.get("protocolVersion"))
                .and_then(Value::as_str),
            Some("2025-11-25")
        );

        assert_eq!(
            handle_line(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            None
        );
        let list = send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        match list.get("result").and_then(|r| r.get("tools")) {
            Some(Value::Array(tools)) => assert_eq!(tools.len(), TOOLS.len()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn envelope_errors() {
        let code = |reply: Value| reply.get("error").and_then(|e| e.get("code")).cloned();
        assert_eq!(code(send("{nope")), Some(Value::Number("-32700".into())));
        assert_eq!(code(send("[]")), Some(Value::Number("-32600".into())));
        assert_eq!(
            code(send(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)),
            Some(Value::Number("-32600".into()))
        );
        assert_eq!(
            code(send(r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#)),
            Some(Value::Number("-32600".into()))
        );
        assert_eq!(
            code(send(r#"{"jsonrpc":"2.0","id":1,"method":"nope"}"#)),
            Some(Value::Number("-32601".into()))
        );
        assert_eq!(
            code(send(
                r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#
            )),
            Some(Value::Number("-32602".into()))
        );
        let unknown = send(&modern(3, "tools/call", r#""name":"fetch","arguments":{}"#));
        assert_eq!(code(unknown), Some(Value::Number("-32602".into())));
        assert_eq!(handle_line(b"   \r\n"), None);
        assert_eq!(
            handle_line(br#"{"jsonrpc":"2.0","id":5,"result":{}}"#),
            None
        );
        assert!(handle_line(b"\xff").unwrap().contains("-32700"));
    }

    #[test]
    fn batches() {
        let reply = handle_line(
            br#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#,
        )
        .unwrap();
        assert_eq!(
            reply,
            r#"[{"jsonrpc":"2.0","id":1,"result":{}},{"jsonrpc":"2.0","id":2,"result":{}}]"#
        );
    }

    const PAGE: &str = r#"<html lang=en><head><title>Shop</title><meta name=description content="Things"><base href="/shop/"></head><body>
        <nav><a href="/">Home</a></nav>
        <main><h1>Gadgets</h1>
          <div class=card><h2>Widget</h2><span class=price data-value=9.5>$9.50</span><a href="widget">More</a><span class=tag>new</span><span class=tag>blue</span></div>
          <div class=card><h2>Gizmo</h2><span class=price data-value=12>$12</span><a href="gizmo">More</a></div>
          <table><tr><th>A<th>B<tr><td colspan=2>x</table>
          <img src=a.png>
        </main></body></html>"#;

    fn page_args(extra: &str) -> String {
        format!(r#"{{"html":{}{extra}}}"#, json::string(PAGE))
    }

    #[test]
    fn select_tool() {
        let result = call(
            "select",
            &page_args(r#","selector":".card h2","limit":1,"include_html":true"#),
        );
        assert!(!is_error(&result));
        let s = result.get("structuredContent").unwrap();
        assert_eq!(s.get("count"), Some(&Value::Number("2".into())));
        assert_eq!(s.get("truncated"), Some(&Value::Bool(true)));
        assert_eq!(text_of(&result), s.to_json());
        let first = match s.get("matches") {
            Some(Value::Array(m)) => m[0].clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(first.get("text").and_then(Value::as_str), Some("Widget"));
        assert_eq!(
            first.get("html").and_then(Value::as_str),
            Some("<h2>Widget</h2>")
        );

        let cut = call("select", &page_args(r#","selector":"h1","max_chars":3"#));
        assert!(
            text_of(&cut).contains(r#""text":"Gad…""#),
            "{}",
            text_of(&cut)
        );
    }

    #[test]
    fn selector_errors_are_tool_errors() {
        let result = call("select", &page_args(r#","selector":"a:hover""#));
        assert!(is_error(&result));
        assert!(
            text_of(&result).contains("invalid selector"),
            "{}",
            text_of(&result)
        );
        let missing = call("select", &page_args(""));
        assert!(is_error(&missing));
        assert!(text_of(&missing).contains("missing required argument `selector`"));
        let unknown = call("text", &page_args(r#","selecter":"h1""#));
        assert!(
            text_of(&unknown).contains("unknown argument `selecter`"),
            "{}",
            text_of(&unknown)
        );
        let wrong_type = call("select", &page_args(r#","selector":"h1","limit":"5""#));
        assert!(text_of(&wrong_type).contains("`limit` must be an integer from 1 to 1000"));
    }

    #[test]
    fn base_url_errors_are_tool_errors() {
        for bad in ["not a url", "/relative/", "htps://", "https://"] {
            for tool in [
                "links", "forms", "metadata", "markdown", "chunks", "extract",
            ] {
                let args = match tool {
                    "extract" => {
                        format!(r#"{{"html":"<p>x</p>","fields":{{"t":"p"}},"base_url":"{bad}"}}"#)
                    }
                    _ => format!(r#"{{"html":"<a href=/a>A</a>","base_url":"{bad}"}}"#),
                };
                let res = call(tool, &args);
                assert!(is_error(&res), "{tool} should error on base_url={bad}");
                assert!(
                    text_of(&res).contains("`base_url` must be an absolute URL (scheme://…)"),
                    "unexpected error message for {tool}: {}",
                    text_of(&res)
                );
            }
        }
    }

    #[test]
    fn markdown_and_text_tools() {
        let md = call(
            "markdown",
            &page_args(r#","main":true,"base_url":"https://example.com/""#),
        );
        let md = text_of(&md);
        assert!(md.starts_with("# Gadgets"), "{md}");
        assert!(
            md.contains("[More](https://example.com/shop/widget)"),
            "{md}"
        );
        assert!(!md.contains("Home"), "{md}");

        let text = call("text", &page_args(r#","selector":".card h2""#));
        assert_eq!(text_of(&text), "Widget\n\nGizmo");
        let doc = call(
            "markdown",
            &page_args(r#","main":true,"selector":"h2","frontmatter":true"#),
        );
        assert_eq!(
            text_of(&doc),
            "---\ntitle: \"Shop\"\ndescription: \"Things\"\nlang: \"en\"\nword_count: 2\n---\n\n## Widget\n\n## Gizmo"
        );
        let doc = call(
            "markdown",
            &page_args(r#","selector":"h1","frontmatter":false"#),
        );
        assert_eq!(text_of(&doc), "# Gadgets");
        assert_eq!(
            doc.get("structuredContent").map(Value::to_json).as_deref(),
            Some(
                r##"{"markdown":"# Gadgets","estimated_tokens":3,"truncated":false,"next_offset":null,"total_chars":9}"##
            )
        );
        let bad = call("markdown", &page_args(r#","frontmatter":"yes""#));
        assert!(is_error(&bad));
        assert_eq!(text_of(&bad), "`frontmatter` must be true or false");

        let none = call("markdown", &page_args(r#","selector":"video""#));
        assert_eq!(text_of(&none), "No elements match the selector.");
        assert_eq!(
            none.get("structuredContent").map(Value::to_json).as_deref(),
            Some(
                r#"{"markdown":"","estimated_tokens":0,"truncated":false,"next_offset":null,"total_chars":0}"#
            )
        );
        let none = call("text", &page_args(r#","selector":"video""#));
        assert_eq!(text_of(&none), "No elements match the selector.");
        let none_chunks = call("chunks", &page_args(r#","selector":"video""#));
        assert_eq!(text_of(&none_chunks), "No elements match the selector.");
        let none_tables = call("tables", &page_args(r#","selector":"video""#));
        assert_eq!(text_of(&none_tables), "No elements match the selector.");
    }

    #[test]
    fn llm_preset() {
        let html = r##"<h2 id=a>A<a href="#a">#</a></h2><p><a href="/x?utm_source=y&amp;k=1">x</a> <a href="#b">b</a> <img src="data:image/png;base64,AA" alt="dot"> <img src="/c.png" alt="chart"></p>"##;
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let md = |extra: &str| text_of(&call("markdown", &args(extra)));
        assert_eq!(md(r#","preset":"llm""#), "## A\n\n[x](/x?k=1) b dot chart");
        assert_eq!(
            md(r#","preset":"llm","images":"keep""#),
            "## A\n\n[x](/x?k=1) b dot ![chart](/c.png)"
        );
        // drop_data_uris given explicitly wins over the preset.
        assert_eq!(
            md(r#","preset":"llm","images":"keep","drop_data_uris":false"#),
            "## A\n\n[x](/x?k=1) b ![dot](data:image/png;base64,AA) ![chart](/c.png)"
        );
        assert_eq!(md(r#","preset":"default""#), md(""));
        assert_ne!(md(r#","preset":"llm""#), md(""));
        let chunks = call("chunks", &args(r#","preset":"llm""#));
        assert!(
            text_of(&chunks).contains(r###""markdown":"## A\n\n[x](/x?k=1) b dot chart""###),
            "{}",
            text_of(&chunks)
        );
        let bad = call("markdown", &args(r#","preset":"tiny""#));
        assert!(is_error(&bad));
        assert_eq!(
            text_of(&bad),
            "unknown preset `tiny`; expected default or llm"
        );
    }

    #[test]
    fn skip_and_keep_tags() {
        let html = "<nav>Menu</nav><h1>T</h1><p>x<sup>2</sup><aside>ad</aside></p>";
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let md = |extra: &str| text_of(&call("markdown", &args(extra)));
        assert_eq!(md(""), "Menu\n\n# T\n\nx2\n\nad");
        assert_eq!(
            md(r#","skip_tags":["nav","ASIDE"],"keep_tags":["sup"]"#),
            "# T\n\nx<sup>2</sup>"
        );
        let chunks = call("chunks", &args(r#","skip_tags":["nav","aside"]"#));
        assert!(
            text_of(&chunks).contains(r###""markdown":"# T\n\nx2""###),
            "{}",
            text_of(&chunks)
        );
        for bad in [r#","skip_tags":"nav""#, r#","keep_tags":[1]"#] {
            let result = call("markdown", &args(bad));
            assert!(is_error(&result), "{bad}");
            assert!(
                text_of(&result).contains("must be a list of strings"),
                "{bad}"
            );
        }
    }

    #[test]
    fn outline_tool() {
        let result = call("outline", &page_args(""));
        assert!(!is_error(&result));
        let text = text_of(&result);
        assert!(text.contains("[1] navigation"));
        assert!(text.contains("link \"Home\" -> nav > a"));
        assert!(text.contains("heading 1 \"Gadgets\""));
        assert!(text.contains("heading 2 \"Widget\""));

        let structured = result.get("structuredContent").unwrap();
        assert_eq!(structured.get("count"), Some(&Value::Number("8".into())));
        let outline = structured.get("outline").unwrap();
        match outline {
            Value::Array(items) => {
                assert_eq!(items.len(), 8);
                assert_eq!(items[0].get("ref"), Some(&Value::Number("1".into())));
                assert_eq!(
                    items[0].get("role").and_then(Value::as_str),
                    Some("navigation")
                );
                assert_eq!(items[1].get("ref"), Some(&Value::Number("2".into())));
                assert_eq!(items[1].get("role").and_then(Value::as_str), Some("link"));
                assert_eq!(items[1].get("name").and_then(Value::as_str), Some("Home"));
            }
            other => panic!("{other:?}"),
        }

        // Scoped outline
        let scoped = call("outline", &page_args(r#","selector":"nav""#));
        assert!(!is_error(&scoped));
        let s_text = text_of(&scoped);
        assert!(s_text.contains("navigation"));
        assert!(s_text.contains("link \"Home\""));
        assert!(!s_text.contains("Gadgets"));
        let s_structured = scoped.get("structuredContent").unwrap();
        assert_eq!(s_structured.get("count"), Some(&Value::Number("2".into())));
        assert_eq!(s_structured.get("nodes"), None);

        // Nested matches: each control once, and the text refs are the
        // structured refs.
        let nested = call(
            "outline",
            r#"{"html":"<nav><a href=/>Home</a><a href=/b>B</a></nav>","selector":"nav, nav a"}"#,
        );
        assert_eq!(
            text_of(&nested),
            "[1] navigation\n[2]   link \"Home\" -> nav > a:nth-of-type(1)\n[3]   link \"B\" -> nav > a:nth-of-type(2)"
        );
        let n_structured = nested.get("structuredContent").unwrap();
        assert_eq!(n_structured.get("count"), Some(&Value::Number("3".into())));

        // Invalid selector
        let bad = call("outline", &page_args(r#","selector":"a:hover""#));
        assert!(is_error(&bad));
    }

    #[test]
    fn extract_tool() {
        let result = call(
            "extract",
            &page_args(
                r#","selector":".card","fields":{"name":"h2","price":".price@data-value","tags":".tag[]","url":"a@href"},"base_url":"https://example.com/""#,
            ),
        );
        assert!(!is_error(&result), "{}", text_of(&result));
        assert_eq!(
            text_of(&result),
            r#"{"count":2,"next_cursor":null,"results":[{"name":"Widget","price":"9.5","tags":["new","blue"],"url":"https://example.com/shop/widget"},{"name":"Gizmo","price":"12","tags":[],"url":"https://example.com/shop/gizmo"}]}"#
        );
        let bad = call("extract", &page_args(r#","fields":{"x":"a:hover"}"#));
        assert!(is_error(&bad));
        assert!(
            text_of(&bad).starts_with("field x: invalid selector"),
            "{}",
            text_of(&bad)
        );
    }

    #[test]
    fn links_metadata_tables_chunks_lint() {
        let links = call(
            "links",
            &page_args(r#","selector":"main","base_url":"https://example.com/""#),
        );
        assert_eq!(
            text_of(&links),
            r#"{"count":2,"next_cursor":null,"links":[{"url":"https://example.com/shop/widget","text":"More"},{"url":"https://example.com/shop/gizmo","text":"More"}]}"#
        );

        let meta = call("metadata", &page_args(""));
        let meta = meta.get("structuredContent").unwrap();
        assert_eq!(meta.get("title").and_then(Value::as_str), Some("Shop"));
        assert_eq!(meta.get("lang").and_then(Value::as_str), Some("en"));

        let tables = call("tables", &page_args(""));
        assert_eq!(
            text_of(&tables),
            r#"{"count":1,"next_cursor":null,"tables":[{"rows":[["A","B"],["x","x"]]}]}"#
        );
        let wrapper = call(
            "tables",
            r##"{"html":"<div id=r><table><tr><td>1</table></div>","selector":"#r"}"##,
        );
        assert_eq!(
            text_of(&wrapper),
            r#"{"count":1,"next_cursor":null,"tables":[{"rows":[["1"]]}]}"#
        );

        let chunks = call("chunks", &page_args(r#","main":true,"max_chars":40"#));
        let chunks = chunks
            .get("structuredContent")
            .and_then(|s| s.get("chunks"))
            .unwrap();
        match chunks {
            Value::Array(items) => {
                assert!(items.len() > 1);
                assert_eq!(
                    items[1].get("context").and_then(Value::as_str),
                    Some("Gadgets > Widget")
                );
                for item in items {
                    let md = item.get("markdown").and_then(Value::as_str).unwrap();
                    let tokens = domq::estimated_tokens(md).to_string();
                    assert_eq!(item.get("estimated_tokens"), Some(&Value::Number(tokens)));
                }
            }
            other => panic!("{other:?}"),
        }

        let lint = call("lint", &page_args(""));
        let lint = lint.get("structuredContent").unwrap();
        assert_eq!(
            lint.get("errors"),
            Some(&Value::Number("1".into())),
            "{}",
            lint.to_json()
        );
        assert!(lint.to_json().contains("img-alt"));
        // Inline suppressions apply here too.
        let lint = call(
            "lint",
            r#"{"html":"<!-- domq-disable-next-line img-alt -->\n<img src=a width=1 height=1>"}"#,
        );
        assert_eq!(
            text_of(&lint),
            r#"{"errors":0,"warnings":0,"notes":0,"count":0,"next_cursor":null,"findings":[]}"#
        );
    }

    /// Without `base_url`, an absolute `<base href>` resolves URLs in every
    /// tool, as `links` already did; a relative one, or none, leaves them as
    /// written (#42).
    #[test]
    fn links_region() {
        let html = r#"<header><a href="/">Shop</a></header><nav><a href="/packs">Packs</a></nav>
            <main><h1>Packs</h1><p>Daypacks and trekking packs, each tested for a season on real trails. Read the <a href="/guide">fitting guide</a> first.</p>
            <p>Every pack comes with a two-year warranty and free repairs for life.</p>
            <nav class=pagination><a href="?page=2">2</a> <a href="?page=2">Next</a></nav></main>
            <footer><a href="/privacy">Privacy</a></footer>"#;
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let content = call("links", &args(r#","region":"content""#));
        assert_eq!(
            text_of(&content),
            r#"{"count":1,"next_cursor":null,"links":[{"url":"/guide","text":"fitting guide"}]}"#
        );
        let pages = call(
            "links",
            &args(r#","region":"Pagination","base_url":"https://shop.example/packs""#),
        );
        assert_eq!(
            text_of(&pages),
            r#"{"count":2,"next_cursor":null,"links":[{"url":"https://shop.example/packs?page=2","text":"2"},{"url":"https://shop.example/packs?page=2","text":"Next"}]}"#
        );
        let both = call("links", &args(r#","region":"footer","selector":"main""#));
        assert_eq!(
            text_of(&both),
            r#"{"count":0,"next_cursor":null,"links":[]}"#
        );
        let bad = call("links", &args(r#","region":"body""#));
        assert!(is_error(&bad));
        assert!(
            text_of(&bad).contains("unknown region `body`"),
            "{}",
            text_of(&bad)
        );
    }

    #[test]
    fn forms_tool() {
        let html = r#"<base href="/shop/"><form action="search"><input name=q placeholder="Search"></form>
            <main><form id=buy action="cart" method=post>
              <label>Size <select name=size><option>S<option selected>M</select></label>
              <label><input type=checkbox name=gift> Gift wrap</label>
              <input type=hidden name=csrf value=t>
              <button name=op value=buy>Buy now</button>
            </form></main>"#;
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let result = call(
            "forms",
            &args(r#","selector":"main","base_url":"https://example.com/""#),
        );
        assert!(!is_error(&result));
        assert_eq!(
            text_of(&result),
            concat!(
                r#"{"count":1,"next_cursor":null,"forms":[{"action":"https://example.com/shop/cart","method":"post","#,
                r#""enctype":"application/x-www-form-urlencoded","id":"buy","name":null,"fields":["#,
                r#"{"name":"size","type":"select-one","label":"Size","value":"M","required":false,"disabled":false,"readonly":false,"#,
                r#""options":[{"value":"S","label":"S","selected":false,"disabled":false},{"value":"M","label":"M","selected":true,"disabled":false}]},"#,
                r#"{"name":"gift","type":"checkbox","label":"Gift wrap","value":"on","required":false,"disabled":false,"readonly":false,"checked":false},"#,
                r#"{"name":"csrf","type":"hidden","label":null,"value":"t","required":false,"disabled":false,"readonly":false}],"#,
                r#""submit_buttons":[{"name":"op","value":"buy","label":"Buy now","action":null,"method":null,"disabled":false}]}]}"#
            )
        );
        // Without base_url, a relative <base href> has nothing to anchor to:
        // actions stay as written, as links do.
        let all = call("forms", &args(""));
        assert!(all.get("structuredContent").is_some());
        let first = text_of(&all);
        assert!(
            first.starts_with(r#"{"count":2,"next_cursor":null,"forms":[{"action":"search""#),
            "{first}"
        );
        // A page of one form, then the rest from its cursor.
        let one = text_of(&call("forms", &args(r#","limit":1"#)));
        assert!(!one.contains(r#""next_cursor":null"#), "{one}");
        assert!(one.contains(r#""action":"search""#) && !one.contains(r#""id":"buy""#));
        let none = call("forms", r#"{"html":"<input name=q>"}"#);
        assert_eq!(
            text_of(&none),
            r#"{"count":0,"next_cursor":null,"forms":[]}"#
        );
        let bad = call("forms", &args(r#","selector":"a:hover""#));
        assert!(is_error(&bad));
    }

    #[test]
    fn base_href_counts_without_base_url() {
        let page = |base: &str| {
            format!(
                r#"<head>{base}<link rel=canonical href="c.html"></head><p><a href="x.html">X</a></p>"#
            )
        };
        let args = |html: &str, extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let canonical = |html: &str, extra: &str| {
            let meta = call("metadata", &args(html, extra));
            let meta = meta.get("structuredContent").unwrap();
            meta.get("canonical")
                .and_then(Value::as_str)
                .map(String::from)
        };
        // The tools that take `base_url`, and `select`, which does not.
        let tools = |html: &str, extra: &str| {
            [
                text_of(&call("markdown", &args(html, extra))),
                text_of(&call(
                    "extract",
                    &args(html, &format!(r#","fields":{{"u":"a@href"}}{extra}"#)),
                )),
                text_of(&call("chunks", &args(html, extra))),
                text_of(&call("links", &args(html, extra))),
            ]
        };
        let select = |html: &str| {
            text_of(&call(
                "select",
                &args(html, r#","selector":"a","include_html":true"#),
            ))
        };

        let absolute = page(r#"<base href="https://e.com/d/">"#);
        assert_eq!(
            canonical(&absolute, "").as_deref(),
            Some("https://e.com/d/c.html")
        );
        for out in tools(&absolute, "").into_iter().chain([select(&absolute)]) {
            assert!(out.contains("https://e.com/d/x.html"), "{out}");
        }
        // With `base_url`, a relative `<base href>` resolves against it.
        let relative = page(r#"<base href="/d/">"#);
        let with_page = r#","base_url":"https://p.com/a/b""#;
        assert_eq!(
            canonical(&relative, with_page).as_deref(),
            Some("https://p.com/d/c.html")
        );
        for out in tools(&relative, with_page) {
            assert!(out.contains("https://p.com/d/x.html"), "{out}");
        }
        // Without it, a relative `<base href>` or none changes nothing.
        for html in [relative, page("")] {
            assert_eq!(canonical(&html, "").as_deref(), Some("c.html"));
            let [markdown, extract, chunks, _] = tools(&html, "");
            assert_eq!(markdown, "[X](x.html)");
            assert_eq!(
                extract,
                r#"{"count":1,"next_cursor":null,"results":[{"u":"x.html"}]}"#
            );
            assert!(chunks.contains("[X](x.html)"), "{chunks}");
            let select = select(&html);
            assert!(select.contains(r#"href=\"x.html\""#), "{select}");
        }
    }

    /// A page over the parse budget is read as far as it fits, and every
    /// tool says so: a note for the model, `input_truncated` for programs.
    #[test]
    fn pages_over_the_parse_budget_are_reported() {
        let deep = format!(
            "<h1>Top</h1>{}<p>too deep</p>{}<p>after</p>",
            "<div>".repeat(600),
            "</div>".repeat(600)
        );
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(&deep));
        let md = call("markdown", &args(""));
        assert!(!is_error(&md));
        assert_eq!(text_of(&md), "# Top\n\nafter");
        let note = match md.get("content") {
            Some(Value::Array(items)) => items.get(1).and_then(|i| i.get("text")).cloned(),
            _ => None,
        };
        let note = note.and_then(|n| n.as_str().map(String::from)).unwrap();
        assert!(
            note.contains("parse budget") && note.contains("512"),
            "{note}"
        );
        assert_eq!(
            md.get("structuredContent")
                .and_then(|s| s.get("input_truncated")),
            Some(&Value::Bool(true))
        );
        for (tool, extra) in [
            ("text", ""),
            ("select", r#","selector":"p""#),
            ("links", ""),
            ("metadata", ""),
            ("outline", ""),
            ("tables", ""),
            ("chunks", ""),
            ("lint", ""),
            ("extract", r#","fields":{"p":"p[]"}"#),
        ] {
            let result = call(tool, &args(extra));
            assert!(!is_error(&result), "{tool}");
            let content = result
                .get("content")
                .map(Value::to_json)
                .unwrap_or_default();
            assert!(content.contains("parse budget"), "{tool}: {content}");
            if let Some(s) = result.get("structuredContent") {
                assert_eq!(s.get("input_truncated"), Some(&Value::Bool(true)), "{tool}");
            }
        }
        // A page that fits says nothing.
        let fits = call("markdown", &page_args(""));
        assert!(!fits.to_json().contains("input_truncated"));
        assert!(!fits.to_json().contains("parse budget"));
        // Every output schema lists the field.
        for tool in TOOLS.iter().filter(|t| t.output.is_some()) {
            assert!(
                tool.definition().contains("input_truncated"),
                "{}",
                tool.name
            );
        }
        assert_eq!(with_field("{}".into(), "a", "1"), r#"{"a":1}"#);
        assert_eq!(
            with_field(r#"{"b":2}"#.into(), "a", "1"),
            r#"{"b":2,"a":1}"#
        );
    }

    #[test]
    fn legacy_tool_calls_have_no_modern_fields() {
        let reply = send(&format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"text","arguments":{}}}}}"#,
            r#"{"html":"<p>Hi</p>"}"#
        ));
        let result = reply.get("result").unwrap();
        assert!(result.get("resultType").is_none() && result.get("_meta").is_none());
        assert_eq!(text_of(result), "Hi");
    }

    #[test]
    fn cut_counts_characters() {
        assert_eq!(cut("héllo".to_string(), 2), "hé…");
        assert_eq!(cut("hé".to_string(), 2), "hé");
        assert_eq!(cut("abc".to_string(), 0), "abc");
    }

    /// Every tool takes `html` or `path`, so neither is required by the
    /// schema; the instructions mention `path` only when it can be used.
    #[test]
    fn every_tool_takes_html_or_a_path() {
        for tool in TOOLS {
            let schema = json::parse(tool.input).expect("schema");
            let props = schema.get("properties").expect("properties");
            assert!(props.get("html").is_some() && props.get("path").is_some());
            let required = schema.get("required").map(Value::to_json);
            assert!(
                !required.unwrap_or_default().contains("html"),
                "{}",
                tool.name
            );
        }
        let reading = McpOptions {
            allow_read: vec![std::env::temp_dir()],
            ..McpOptions::default()
        };
        assert!(instructions(&reading).contains("pass its `path`"));
        assert_eq!(instructions(&McpOptions::default()), INSTRUCTIONS);
        let missing = call("text", "{}");
        assert_eq!(text_of(&missing), "missing required argument `html`");
        let reply = super::handle_line(
            modern(9, "tools/call", r#""name":"text","arguments":{}"#).as_bytes(),
            &reading,
        )
        .expect("reply");
        assert!(reply.contains("missing required argument `html` (or `path`)"));
    }

    #[test]
    fn text_windows_end_at_line_breaks() {
        let text = "one two\nthree four\nfive";
        assert_eq!(text_window(text, 0, 0), (text, None));
        assert_eq!(text_window(text, 0, 100), (text, None));
        // A line break in the second half of the window ends the part…
        assert_eq!(text_window(text, 0, 12), ("one two\n", Some(8)));
        // …else a space…
        assert_eq!(text_window(text, 8, 8), ("three ", Some(14)));
        // …else the window is cut where it ends.
        assert_eq!(text_window("abcdefgh", 2, 3), ("cde", Some(5)));
        assert_eq!(text_window(text, 24, 5), ("", None));
        // Characters, not bytes.
        assert_eq!(text_window("ééé ééé", 1, 3), ("éé ", Some(4)));
    }

    /// A page whose results are long: 30 sections, each a heading, a
    /// paragraph with a link and a table.
    fn long_page() -> String {
        (1..=30)
            .map(|i| {
                format!(
                    "<h2>Part {i}</h2><p>Paragraph {i} is about <a href=/p{i}>page {i}</a> and \
                     runs on for a while, so that the text is long.</p>\
                     <table><tr><td>{i}</table><img src=i{i}.png>"
                )
            })
            .collect()
    }

    #[test]
    fn markdown_and_text_come_in_parts() {
        let page = long_page();
        for tool in ["markdown", "text"] {
            let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(&page));
            let whole = call(tool, &args(r#","max_chars":0"#));
            let whole_text = text_of(&whole);
            assert_eq!(field(&whole, "truncated"), Value::Bool(false));
            assert_eq!(field(&whole, "next_offset"), Value::Null);
            assert_eq!(texts_of(&whole).len(), 1, "no note when it is all there");
            let total = whole_text.chars().count();
            assert_eq!(
                field(&whole, "total_chars"),
                Value::Number(total.to_string())
            );
            // The default part is all of it: the page is short of 40,000.
            assert_eq!(text_of(&call(tool, &args(""))), whole_text);

            let mut parts = String::new();
            let mut offset = 0;
            let mut calls = 0;
            loop {
                let part = call(
                    tool,
                    &args(&format!(r#","max_chars":500,"offset":{offset}"#)),
                );
                assert!(!is_error(&part), "{}", text_of(&part));
                let text = text_of(&part);
                assert!(text.chars().count() <= 500);
                assert_eq!(field(&part, tool), Value::String(text.clone()));
                parts.push_str(&text);
                calls += 1;
                match field(&part, "next_offset") {
                    Value::Number(next) => {
                        assert_eq!(field(&part, "truncated"), Value::Bool(true));
                        // Parts end at a line break or a space.
                        assert!(text.ends_with(['\n', ' ']), "{text:?}");
                        let note = texts_of(&part).pop().unwrap_or_default();
                        assert!(note.contains(&format!("offset {next}")), "{note}");
                        offset = next.parse().unwrap();
                    }
                    _ => break,
                }
            }
            assert!(calls > 3, "{tool}: {calls} calls");
            assert_eq!(parts, whole_text, "{tool}: the parts make the whole");

            let past = call(tool, &args(&format!(r#","offset":{}"#, total + 1)));
            assert!(is_error(&past));
            assert!(
                text_of(&past).contains("past the end"),
                "{}",
                text_of(&past)
            );
        }
    }

    #[test]
    fn lists_come_in_pages() {
        let page = long_page();
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(&page));
        for (tool, extra, key) in [
            ("links", "", "links"),
            ("select", r#","selector":"p""#, "matches"),
            ("tables", "", "tables"),
            ("chunks", r#","max_chars":120"#, "chunks"),
            ("outline", "", "outline"),
            (
                "extract",
                r#","selector":"p","fields":{"a":"a@href"}"#,
                "results",
            ),
            ("lint", "", "findings"),
        ] {
            let all = call(tool, &args(&format!(r#"{extra},"limit":1000"#)));
            assert_eq!(field(&all, "next_cursor"), Value::Null, "{tool}");
            let Value::Array(everything) = field(&all, key) else {
                panic!("{tool}: {}", all.to_json());
            };
            let count = everything.len();
            assert!(count >= 30, "{tool}: {count}");
            assert_eq!(
                field(&all, "count"),
                Value::Number(count.to_string()),
                "{tool}"
            );

            let mut items = Vec::new();
            let mut cursor = String::new();
            let mut pages = 0;
            loop {
                let more = if cursor.is_empty() {
                    String::new()
                } else {
                    format!(r#","cursor":"{cursor}""#)
                };
                let part = call(tool, &args(&format!(r#"{extra},"limit":7{more}"#)));
                assert!(!is_error(&part), "{tool}: {}", text_of(&part));
                let Value::Array(page_items) = field(&part, key) else {
                    panic!("{tool}");
                };
                assert!(page_items.len() <= 7);
                items.extend(page_items);
                pages += 1;
                match field(&part, "next_cursor") {
                    Value::String(next) => cursor = next,
                    _ => break,
                }
            }
            assert_eq!(pages, count.div_ceil(7), "{tool}");
            assert_eq!(items, everything, "{tool}: the pages make the whole list");
        }
        // The outline's text is the page too, refs and all, with a note.
        let first = call("outline", &args(r#","limit":2"#));
        let cursor = cursor_of(&first);
        let second = call(
            "outline",
            &args(&format!(r#","limit":2,"cursor":"{cursor}""#)),
        );
        let texts = texts_of(&second);
        assert!(
            texts[0].starts_with("[3] heading 2 \"Part 2\""),
            "{}",
            texts[0]
        );
        assert_eq!(texts[0].lines().count(), 2);
        assert!(texts[1].contains("cursor \""), "{}", texts[1]);
        // select keeps `truncated`.
        let first = call("select", &args(r#","selector":"p","limit":29"#));
        assert_eq!(field(&first, "truncated"), Value::Bool(true));
        let cursor = cursor_of(&first);
        let last = call(
            "select",
            &args(&format!(
                r#","selector":"p","limit":29,"cursor":"{cursor}""#
            )),
        );
        assert_eq!(field(&last, "truncated"), Value::Bool(false));
        // Bad cursors and limits are tool errors.
        for (extra, message) in [
            (r#","cursor":"31""#, "invalid cursor"),
            (r#","cursor":"abc""#, "invalid cursor"),
            (r#","cursor":"2:0000000000000000""#, "invalid cursor"),
            (r#","cursor":5"#, "`cursor` must be a string"),
            (r#","limit":0"#, "`limit` must be an integer from 1 to 5000"),
            (
                r#","limit":5001"#,
                "`limit` must be an integer from 1 to 5000",
            ),
        ] {
            let bad = call("links", &args(extra));
            assert!(is_error(&bad), "{extra}");
            assert!(text_of(&bad).contains(message), "{}", text_of(&bad));
        }
        // The last page of a list: one item, and no cursor after it.
        let first = call("links", &args(r#","limit":29"#));
        let cursor = cursor_of(&first);
        let last = call(
            "links",
            &args(&format!(r#","limit":29,"cursor":"{cursor}""#)),
        );
        let Value::Array(links) = field(&last, "links") else {
            panic!("no links");
        };
        assert_eq!(links.len(), 1);
        assert_eq!(field(&last, "next_cursor"), Value::Null);
    }

    /// A cursor belongs to the call that made it: one from another tool,
    /// another page or another set of arguments is refused.
    #[test]
    fn a_cursor_belongs_to_its_call() {
        let page = long_page();
        let other_page = format!("<p>{}</p>", "other page. ".repeat(30));
        let args = |html: &str, extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(html));
        let first = call("select", &args(&page, r#","selector":"p","limit":10"#));
        let cursor = cursor_of(&first);
        // The same call gets the next page.
        let second = call(
            "select",
            &args(
                &page,
                &format!(r#","selector":"p","limit":10,"cursor":"{cursor}""#),
            ),
        );
        assert!(!is_error(&second), "{}", text_of(&second));
        let Value::Array(matches) = field(&second, "matches") else {
            panic!("no matches");
        };
        assert_eq!(matches.len(), 10);
        // Another selector: refused.
        let other = call(
            "select",
            &args(
                &page,
                &format!(r#","selector":"h2","limit":10,"cursor":"{cursor}""#),
            ),
        );
        assert!(is_error(&other), "{}", text_of(&other));
        assert!(
            text_of(&other).contains("invalid cursor"),
            "{}",
            text_of(&other)
        );
        // Another tool: refused.
        let other = call(
            "links",
            &args(&page, &format!(r#","limit":10,"cursor":"{cursor}""#)),
        );
        assert!(is_error(&other), "{}", text_of(&other));
        // Another page: refused.
        let other = call(
            "select",
            &args(
                &other_page,
                &format!(r#","selector":"p","limit":10,"cursor":"{cursor}""#),
            ),
        );
        assert!(is_error(&other), "{}", text_of(&other));
        // The limit is not part of the list: the cursor still works with
        // another one.
        let other = call(
            "select",
            &args(
                &page,
                &format!(r#","selector":"p","limit":5,"cursor":"{cursor}""#),
            ),
        );
        assert!(!is_error(&other), "{}", text_of(&other));
    }

    /// A cursor belongs to the call that made it: the fields of one
    /// `extract` call and the fields of another are not the same call,
    /// even when one of them names a field the other has as an
    /// argument.
    #[test]
    fn a_cursor_belongs_to_its_fields() {
        let page = "<div class=card><p>A</p></div><div class=card><p>B</p></div>";
        let args = |extra: &str| format!(r#"{{"html":{}{extra}}}"#, json::string(page));
        let first = call(
            "extract",
            &args(r#","fields":{"a":"p"},"selector":".card","limit":1"#),
        );
        let cursor = cursor_of(&first);
        // The same fields, but `selector` is one of them: another call.
        let other = call(
            "extract",
            &args(&format!(
                r#","fields":{{"a":"p","selector":".card"}},"limit":1,"cursor":"{cursor}""#
            )),
        );
        assert!(is_error(&other), "{}", text_of(&other));
        assert!(
            text_of(&other).contains("invalid cursor"),
            "{}",
            text_of(&other)
        );
    }

    #[test]
    fn input_and_output_limits() {
        let page = long_page();
        let args = format!(r#"{{"html":{}}}"#, json::string(&page));
        let small_input = McpOptions {
            max_input_bytes: page.len() - 1,
            ..McpOptions::default()
        };
        for tool in ["markdown", "text", "links", "outline", "lint", "metadata"] {
            let refused = call_with(&small_input, tool, &args);
            assert!(is_error(&refused), "{tool}");
            assert_eq!(
                text_of(&refused),
                format!(
                    "the page is {} bytes, over this server's limit of {} bytes (--max-input-bytes)",
                    page.len(),
                    page.len() - 1
                )
            );
        }
        let fits = McpOptions {
            max_input_bytes: page.len(),
            ..McpOptions::default()
        };
        assert!(!is_error(&call_with(&fits, "markdown", &args)));

        // A result over --max-output-bytes becomes an error that asks for less.
        let small_output = McpOptions {
            max_output_bytes: 2000,
            ..McpOptions::default()
        };
        let refused = call_with(&small_output, "markdown", &args);
        assert!(is_error(&refused));
        assert!(
            text_of(&refused).contains("over this server's limit of 2000 bytes"),
            "{}",
            text_of(&refused)
        );
        assert!(refused.get("structuredContent").is_none());
        let paged = call_with(
            &small_output,
            "markdown",
            &format!(r#"{{"html":{},"max_chars":300}}"#, json::string(&page)),
        );
        assert!(!is_error(&paged), "{}", text_of(&paged));

        // The parse budget comes from the options too.
        let shallow = McpOptions {
            max_depth: 1,
            ..McpOptions::default()
        };
        let result = call_with(&shallow, "text", &args);
        assert_eq!(field(&result, "input_truncated"), Value::Bool(true));
        assert!(
            texts_of(&result)
                .iter()
                .any(|t| t.contains("elements nested 1 deep"))
        );
    }

    #[test]
    fn long_messages_are_skipped() {
        let input = format!("short\n{}\nlast", "x".repeat(100));
        let mut reader = io::BufReader::with_capacity(8, input.as_bytes());
        let mut line = Vec::new();
        let mut read = Vec::new();
        loop {
            let message = read_message(&mut reader, &mut line, 50).unwrap();
            if message == Message::End {
                break;
            }
            read.push((message, String::from_utf8(line.clone()).unwrap()));
        }
        assert_eq!(
            read,
            [
                (Message::Line, "short\n".to_string()),
                (Message::TooLong, String::new()),
                (Message::Line, "last".to_string()),
            ]
        );
        let reply = json::parse(&too_long(50)).unwrap();
        assert_eq!(
            reply.get("error").and_then(|e| e.get("code")),
            Some(&Value::Number("-32600".into()))
        );
        assert_eq!(reply.get("id"), Some(&Value::Null));
        assert_eq!(
            max_message_bytes(&McpOptions::default()),
            (60 << 20) + (1 << 20)
        );
    }
}
