//! `domq mcp --http` and `domq serve`: the real binary on port 0, talked to
//! over plain TCP (and with curl, where it is installed).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A running server, stopped when dropped.
struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Start `domq ARGS` (which must listen on port 0) and wait for the line
/// that says where.
fn start(args: &[&str]) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn domq");
    let mut stderr = BufReader::new(child.stderr.take().expect("stderr"));
    let mut line = String::new();
    stderr.read_line(&mut line).expect("the listening line");
    let port = line
        .split("http://127.0.0.1:")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("no port in {line:?}"));
    Server { child, port }
}

/// A response: status, head and body.
#[derive(Debug)]
struct Response {
    status: u16,
    head: String,
    body: String,
}

impl Response {
    fn parse(raw: &str) -> Response {
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
        let status = head
            .split(' ')
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("no status in {raw:?}"));
        Response {
            status,
            head: head.to_ascii_lowercase(),
            body: body.to_string(),
        }
    }
}

/// Send `raw` (a whole request, which should close the connection) and
/// read the whole response.
fn send(port: u16, raw: &[u8]) -> Response {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    stream.write_all(raw).expect("write");
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    Response::parse(&out)
}

/// A POST of `body` to `path`, with `headers` (each ending in `\r\n`).
fn post(port: u16, path: &str, headers: &str, body: &str) -> Response {
    send(
        port,
        format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
}

/// A JSON-RPC POST to /mcp.
fn rpc(port: u16, headers: &str, body: &str) -> Response {
    post(
        port,
        "/mcp",
        &format!(
            "Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{headers}"
        ),
        body,
    )
}

const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;

#[test]
fn mcp_over_streamable_http() {
    let server = start(&["mcp", "--http", "127.0.0.1:0"]);
    let port = server.port;

    let init = rpc(port, "", INITIALIZE);
    assert_eq!(init.status, 200, "{init:?}");
    assert!(init.head.contains("content-type: application/json"));
    assert!(
        init.body.contains(r#""protocolVersion":"2025-11-25""#),
        "{init:?}"
    );

    let note = rpc(
        port,
        "",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    );
    assert_eq!((note.status, note.body.as_str()), (202, ""));

    let call = rpc(
        port,
        "MCP-Protocol-Version: 2025-11-25\r\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"markdown","arguments":{"html":"<h1>Hi</h1>"}}}"#,
    );
    assert_eq!(call.status, 200);
    assert!(call.body.contains(r##""text":"# Hi""##), "{call:?}");

    let modern = rpc(
        port,
        "MCP-Protocol-Version: 2026-07-28\r\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#,
    );
    assert_eq!(modern.status, 200);
    assert!(modern.body.contains(r#""name":"outline""#));

    // What the transport refuses.
    let get = send(
        port,
        b"GET /mcp HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(get.status, 405);
    assert!(get.head.contains("allow: post, options"), "{get:?}");
    assert_eq!(rpc(port, "", "").status, 400);
    let bad_json = rpc(port, "", "{nope");
    assert_eq!(bad_json.status, 400);
    assert!(bad_json.body.contains("-32700"), "{bad_json:?}");
    assert_eq!(
        post(port, "/other", "Content-Type: application/json\r\n", "{}").status,
        404
    );
    assert_eq!(
        post(port, "/mcp", "Content-Type: text/plain\r\n", INITIALIZE).status,
        415
    );
    let sse_only = post(
        port,
        "/mcp",
        "Content-Type: application/json\r\nAccept: text/event-stream\r\n",
        INITIALIZE,
    );
    assert_eq!(sse_only.status, 406);
    assert_eq!(
        rpc(port, "MCP-Protocol-Version: 1999-01-01\r\n", INITIALIZE).status,
        400
    );

    // DNS rebinding: a page on another site, or another Host name.
    let evil = rpc(port, "Origin: http://evil.example\r\n", INITIALIZE);
    assert_eq!(evil.status, 403);
    assert!(evil.body.contains("Origin"), "{evil:?}");
    let rebound = send(
        port,
        format!(
            "POST /mcp HTTP/1.1\r\nHost: evil.example:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{INITIALIZE}",
            INITIALIZE.len()
        )
        .as_bytes(),
    );
    assert_eq!(rebound.status, 403);
    // A local web client (the MCP Inspector, say) is allowed, with CORS.
    let local = rpc(port, "Origin: http://localhost:6274\r\n", INITIALIZE);
    assert_eq!(local.status, 200);
    assert!(
        local
            .head
            .contains("access-control-allow-origin: http://localhost:6274")
    );
    let preflight = send(
        port,
        b"OPTIONS /mcp HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost:6274\r\nAccess-Control-Request-Method: POST\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(preflight.status, 204);
    assert!(
        preflight
            .head
            .contains("access-control-allow-methods: post")
    );
    assert!(preflight.head.contains("mcp-protocol-version"));
}

#[test]
fn http_framing() {
    let server = start(&["mcp", "--http", "127.0.0.1:0", "--max-input-bytes", "1K"]);
    let port = server.port;
    let ping = r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;

    // Two requests on one kept-alive connection.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    let one = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ping}",
        ping.len()
    );
    let two = one.replace("\r\n\r\n", "\r\nConnection: close\r\n\r\n");
    stream
        .write_all(format!("{one}{two}").as_bytes())
        .expect("write");
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    assert_eq!(out.matches("HTTP/1.1 200 OK").count(), 2, "{out}");
    assert!(out.contains("connection: keep-alive") || out.contains("Connection: keep-alive"));

    // A chunked body.
    let chunked = send(
        port,
        format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            &ping[..5],
            ping.len() - 5,
            &ping[5..]
        )
        .as_bytes(),
    );
    assert_eq!(chunked.status, 200, "{chunked:?}");
    assert!(chunked.body.contains(r#""id":7"#));

    // Expect: 100-continue.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    stream
        .write_all(
            format!(
                "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nExpect: 100-continue\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                ping.len()
            )
            .as_bytes(),
        )
        .expect("write");
    let mut interim = [0u8; 25];
    stream.read_exact(&mut interim).expect("100 Continue");
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream.write_all(ping.as_bytes()).expect("write");
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");

    // Limits: the body (six times 1K, plus 1 MiB), the head, the framing.
    let huge = send(
        port,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 5000000\r\n\r\n",
    );
    assert_eq!(huge.status, 413);
    let fat_head = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nX-Pad: {}\r\n\r\n",
        "x".repeat(70_000)
    );
    assert_eq!(send(port, fat_head.as_bytes()).status, 431);
    assert_eq!(
        send(port, b"POST /mcp HTTP/2.0\r\nHost: localhost\r\n\r\n").status,
        505
    );
    let smuggled = send(
        port,
        b"POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
    );
    assert_eq!(smuggled.status, 400);
    // The page limit still applies to what arrives.
    let page = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"text","arguments":{{"html":"{}"}}}}}}"#,
        "x".repeat(2000)
    );
    let refused = rpc(port, "", &page);
    assert_eq!(refused.status, 200);
    assert!(
        refused
            .body
            .contains("over this server's limit of 1024 bytes")
    );
}

#[test]
fn rest_api() {
    let server = start(&["serve", "127.0.0.1:0"]);
    let port = server.port;

    let index = send(
        port,
        b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(index.status, 200);
    assert!(index.body.contains(r#""POST /markdown""#), "{index:?}");

    let md = post(
        port,
        "/markdown",
        "Content-Type: application/json\r\n",
        r#"{"html":"<h1>Hi</h1><p>A <a href=/x>link</a></p>","base_url":"https://e.com/"}"#,
    );
    assert_eq!(md.status, 200, "{md:?}");
    assert!(
        md.body
            .starts_with(r##"{"markdown":"# Hi\n\nA [link](https://e.com/x)""##),
        "{md:?}"
    );

    // The HTML as the body, the arguments in the query.
    let html = "<nav><a href=/>Home</a></nav><article><h1>Title</h1><p>Body text.</p></article>";
    let text = post(
        port,
        "/text?selector=article",
        "Content-Type: text/html\r\n",
        html,
    );
    assert_eq!(text.status, 200, "{text:?}");
    assert!(
        text.body.starts_with(r#"{"text":"Title\n\nBody text.""#),
        "{text:?}"
    );
    let fields = post(
        port,
        "/extract?fields=%7B%22title%22%3A%22h1%22%7D",
        "Content-Type: application/x-www-form-urlencoded\r\n",
        html,
    );
    assert_eq!(fields.status, 200, "{fields:?}");
    assert!(
        fields.body.contains(r#""results":[{"title":"Title"}]"#),
        "{fields:?}"
    );
    let links = post(port, "/links?limit=1", "", html);
    assert!(links.body.contains(r#""count":1"#), "{links:?}");

    // Mistakes.
    let bad = post(
        port,
        "/select",
        "Content-Type: application/json\r\n",
        r#"{"html":"<p>x</p>","selector":"a:hover"}"#,
    );
    assert_eq!(bad.status, 400);
    assert!(
        bad.body.starts_with(r#"{"error":"invalid selector"#),
        "{bad:?}"
    );
    assert_eq!(post(port, "/nope", "", html).status, 404);
    let get = send(
        port,
        b"GET /markdown HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(get.status, 405);
    let evil = post(port, "/markdown", "Origin: https://evil.example\r\n", html);
    assert_eq!(evil.status, 403);
    assert!(evil.body.starts_with(r#"{"error":"#));
}

#[test]
fn real_client_curl() {
    let Ok(version) = Command::new("curl").arg("--version").output() else {
        return; // No curl here.
    };
    if !version.status.success() {
        return;
    }
    let mcp = start(&["mcp", "--http", "127.0.0.1:0"]);
    let out = Command::new("curl")
        .args([
            "-s",
            "--max-time",
            "10",
            "-H",
            "Content-Type: application/json",
        ])
        .args(["-H", "Accept: application/json, text/event-stream"])
        .args(["-d", INITIALIZE])
        .arg(format!("http://127.0.0.1:{}/mcp", mcp.port))
        .output()
        .expect("curl");
    let body = String::from_utf8_lossy(&out.stdout);
    assert!(body.contains(r#""serverInfo":{"name":"domq""#), "{body}");

    let rest = start(&["serve", "127.0.0.1:0"]);
    // Large enough that curl may ask for 100-continue.
    let page = format!("<h1>Big</h1>{}", "<p>paragraph</p>".repeat(200));
    let out = Command::new("curl")
        .args([
            "-s",
            "--max-time",
            "10",
            "-H",
            "Content-Type: text/html",
            "--data-binary",
        ])
        .arg(&page)
        .arg(format!(
            "http://127.0.0.1:{}/markdown?max_chars=20",
            rest.port
        ))
        .output()
        .expect("curl");
    let body = String::from_utf8_lossy(&out.stdout);
    assert!(
        body.starts_with(r##"{"markdown":"# Big\n\nparagraph\n\n""##)
            && body.contains(r#""truncated":true"#),
        "{body}"
    );
}

#[test]
fn listening_off_loopback_warns() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_domq"))
        .args(["serve", "0.0.0.0:0"])
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stderr = BufReader::new(child.stderr.take().expect("stderr"));
    let (mut first, mut second) = (String::new(), String::new());
    let _ = stderr.read_line(&mut first);
    let _ = stderr.read_line(&mut second);
    let _ = child.kill();
    let _ = child.wait();
    assert!(first.contains("listening on http://0.0.0.0:"), "{first}");
    assert!(second.contains("not a loopback address"), "{second}");
}
