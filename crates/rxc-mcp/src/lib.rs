// SPDX-License-Identifier: MIT
//! rxc-mcp (L5): an MCP (Model Context Protocol) server, so Claude Code and other MCP
//! clients can drive Rxcircuit.
//!
//! JSON-RPC 2.0 over stdio, one message per line (MCP's stdio transport). The server owns
//! the document in-process: one [`session::Session`] (an `rxc_script::Script` on one
//! engine) serves every tool, so Tcl, functions, menus and undo/redo act on the same
//! document. The tools are those of `xc_mcp/xcircuit_mcp.py` (which drives the C
//! XCircuit over a socket) with the same names and arguments, plus `render` and
//! `export_pdf`; see `tools`.
//!
//! Messages are untrusted input: lines are limited to [`MAX_LINE`] bytes, the JSON parser
//! is strict and bounded, arguments are type-checked against the tool schemas, and
//! nothing panics.

pub mod base64;
pub mod catalog;
pub mod json;
pub mod session;
pub mod tools;

use json::Json;
use rxc_engine::Env;
use std::io::{self, BufRead, Write};

/// Server version reported by `initialize`.
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Protocol versions understood; the client's is echoed if listed, else the latest.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
/// Longest message line accepted, in bytes.
pub const MAX_LINE: usize = json::MAX_INPUT;

/// JSON-RPC error codes.
pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

const INSTRUCTIONS: &str = "Drives Rxcircuit, a Rust reimplementation of the XCircuit schematic \
editor, in-process (no window). To find how to do something, use search_functions (a catalog \
of all commands, key functions and menu entries), then describe_function; run them with \
eval_tcl, run_function or run_menu. Use render to look at the drawing (PNG) or export_svg for \
the SVG text. Every change can be undone with undo.";

/// The MCP server: protocol handling over the tools.
pub struct Server {
    pub tools: tools::Tools,
    pub initialized: bool,
}

fn response(id: Json, result: Json) -> String {
    Json::obj([
        ("jsonrpc", Json::str("2.0")),
        ("id", id),
        ("result", result),
    ])
    .to_json()
}

fn error(id: Json, code: i64, message: impl Into<String>) -> String {
    Json::obj([
        ("jsonrpc", Json::str("2.0")),
        ("id", id),
        (
            "error",
            Json::obj([
                ("code", Json::int(code)),
                ("message", Json::str(message.into())),
            ]),
        ),
    ])
    .to_json()
}

impl Server {
    /// A server with a new session on `env` (library directories).
    pub fn new(env: Env) -> Server {
        Server {
            tools: tools::Tools::new(session::Session::new(env)),
            initialized: false,
        }
    }

    /// Handle one message (one line of JSON). Returns the reply line, or `None` for a
    /// notification.
    pub fn handle(&mut self, line: &str) -> Option<String> {
        let msg = match json::parse(line) {
            Ok(m) => m,
            Err(e) => return Some(error(Json::Null, PARSE_ERROR, format!("parse error: {e}"))),
        };
        let Json::Obj(_) = msg else {
            return Some(error(
                Json::Null,
                INVALID_REQUEST,
                "invalid request: expected a JSON-RPC object (batches are not supported)",
            ));
        };
        let id = msg.get("id").cloned();
        // A request id is a string or a number; anything else is invalid.
        if let Some(i) = &id {
            if !matches!(i, Json::Str(_) | Json::Num(_)) {
                return Some(error(
                    Json::Null,
                    INVALID_REQUEST,
                    "invalid request: id must be a string or a number",
                ));
            }
        }
        if msg.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
            return Some(error(
                id.unwrap_or(Json::Null),
                INVALID_REQUEST,
                "invalid request: jsonrpc must be \"2.0\"",
            ));
        }
        let Some(method) = msg.get("method").and_then(Json::as_str) else {
            // a response from the client (we send no requests) or garbage
            return id
                .filter(|_| msg.get("result").is_none() && msg.get("error").is_none())
                .map(|i| error(i, INVALID_REQUEST, "invalid request: no method"));
        };
        let params = msg.get("params").cloned().unwrap_or(Json::Null);
        if !matches!(params, Json::Null | Json::Obj(_) | Json::Arr(_)) {
            return id.map(|i| error(i, INVALID_PARAMS, "params must be an object"));
        }
        let Some(id) = id else {
            // notification: no reply (notifications/initialized, cancelled, ...)
            if method == "notifications/initialized" {
                self.initialized = true;
            }
            return None;
        };
        Some(self.request(id, method, &params))
    }

    fn request(&mut self, id: Json, method: &str, params: &Json) -> String {
        match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Json::as_str);
                let version = asked
                    .filter(|v| PROTOCOL_VERSIONS.contains(v))
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                response(
                    id,
                    Json::obj([
                        ("protocolVersion", Json::str(version)),
                        (
                            "capabilities",
                            Json::obj([("tools", Json::obj([("listChanged", Json::Bool(false))]))]),
                        ),
                        (
                            "serverInfo",
                            Json::obj([
                                ("name", Json::str(tools::SERVER_NAME)),
                                ("version", Json::str(SERVER_VERSION)),
                            ]),
                        ),
                        ("instructions", Json::str(INSTRUCTIONS)),
                    ]),
                )
            }
            "ping" => response(id, Json::obj::<&str>([])),
            "tools/list" => {
                let list: Vec<Json> = self.tools.defs.iter().map(|d| d.to_json()).collect();
                response(id, Json::obj([("tools", Json::Arr(list))]))
            }
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Json::as_str) else {
                    return error(id, INVALID_PARAMS, "tools/call: 'name' must be a string");
                };
                let args = params.get("arguments").cloned().unwrap_or(Json::Null);
                if !matches!(args, Json::Null | Json::Obj(_)) {
                    return error(
                        id,
                        INVALID_PARAMS,
                        "tools/call: 'arguments' must be an object",
                    );
                }
                match self.tools.call(name, &args) {
                    None => error(id, INVALID_PARAMS, format!("unknown tool '{name}'")),
                    Some(r) => {
                        let (content, is_error) = match r {
                            Ok(c) => (c, false),
                            Err(t) => (vec![tools::Content::Text(t)], true),
                        };
                        response(
                            id,
                            Json::obj([
                                (
                                    "content",
                                    Json::Arr(content.iter().map(|c| c.to_json()).collect()),
                                ),
                                ("isError", Json::Bool(is_error)),
                            ]),
                        )
                    }
                }
            }
            _ => error(id, METHOD_NOT_FOUND, format!("method not found: {method}")),
        }
    }
}

/// Read one line of at most `max` bytes (without the line end). `Ok(None)` at end of
/// input; `Ok(Some(Err(..)))` for a line that is too long or not UTF-8 (the rest of the
/// line is skipped).
fn read_line(input: &mut impl BufRead, max: usize) -> io::Result<Option<Result<String, String>>> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    let mut any = false;
    loop {
        let chunk = match input.fill_buf() {
            Ok(c) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if chunk.is_empty() {
            if !any {
                return Ok(None);
            }
            break;
        }
        any = true;
        let (part, done) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (chunk.get(..i).unwrap_or_default(), Some(i + 1)),
            None => (chunk, None),
        };
        if !too_long {
            if buf.len() + part.len() > max {
                too_long = true;
                buf.clear();
            } else {
                buf.extend_from_slice(part);
            }
        }
        let used = done.unwrap_or(chunk.len());
        input.consume(used);
        if done.is_some() {
            break;
        }
    }
    if too_long {
        return Ok(Some(Err(format!(
            "message too large (more than {max} bytes)"
        ))));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(
        String::from_utf8(buf).map_err(|_| "message is not valid UTF-8".to_string()),
    ))
}

/// Serve MCP over `input`/`output` until the input ends.
pub fn serve(mut input: impl BufRead, mut output: impl Write, env: Env) -> io::Result<()> {
    let mut server = Server::new(env);
    serve_with(&mut server, &mut input, &mut output)
}

/// Serve with an existing server (tests).
pub fn serve_with(
    server: &mut Server,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<()> {
    while let Some(line) = read_line(input, MAX_LINE)? {
        let reply = match line {
            Ok(l) if l.trim().is_empty() => continue,
            Ok(l) => server.handle(&l),
            Err(e) => Some(error(Json::Null, PARSE_ERROR, format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            output.write_all(r.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
