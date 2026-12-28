// SPDX-License-Identifier: MIT
//! Tests, adapted from `xc_mcp/tests/test_xc_mcp.py` (protocol, catalog, tools end to end,
//! function and menu tools, refusals) plus the Rxcircuit additions (render, export_pdf,
//! the JSON parser fuzz test, stdio framing).

use super::*;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn env() -> Env {
    Env {
        lib_dirs: vec![root().join("runtime/lib")],
    }
}

fn example(name: &str) -> String {
    root()
        .join("reference/corpus/examples")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

/// A scratch directory under the workspace's target directory.
fn scratch(name: &str) -> PathBuf {
    let d = root()
        .join("target/rxc-mcp-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct T {
    s: Server,
    id: i64,
}

impl T {
    fn new() -> T {
        let mut t = T {
            s: Server::new(env()),
            id: 0,
        };
        let r = t.rpc(
            "initialize",
            r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}"#,
        );
        assert!(r.get("result").is_some(), "{r:?}");
        t
    }

    fn rpc(&mut self, method: &str, params: &str) -> Json {
        self.id += 1;
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"{method}","params":{params}}}"#,
            self.id
        );
        let out = self.s.handle(&line).unwrap();
        let r = json::parse(&out).unwrap();
        assert_eq!(r.get("id").and_then(Json::as_i64), Some(self.id));
        r
    }

    /// Call a tool; returns (text of the first content item, isError).
    fn call(&mut self, tool: &str, args: Json) -> (String, bool) {
        let p = Json::obj([("name", Json::str(tool)), ("arguments", args)]);
        let r = self.rpc("tools/call", &p.to_json());
        let res = r.get("result").unwrap_or_else(|| panic!("{r:?}"));
        let text = res.get("content").unwrap().as_array().unwrap()[0]
            .get("text")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        (text, res.get("isError").and_then(Json::as_bool).unwrap())
    }

    fn ok(&mut self, tool: &str, args: Json) -> String {
        let (t, e) = self.call(tool, args);
        assert!(!e, "{tool} failed: {t}");
        t
    }

    fn err(&mut self, tool: &str, args: Json) -> String {
        let (t, e) = self.call(tool, args);
        assert!(e, "{tool} should fail: {t}");
        t
    }

    fn tcl(&mut self, script: &str) -> String {
        self.ok("eval_tcl", a(&[("script", script)]))
    }
}

/// String arguments.
fn a(kv: &[(&str, &str)]) -> Json {
    Json::obj(kv.iter().map(|(k, v)| (*k, Json::str(*v))))
}

fn none() -> Json {
    Json::obj::<&str>([])
}

// ------------------------------------------------------------------ protocol

#[test]
fn mcp_protocol_handshake() {
    let mut s = Server::new(env());
    let msgs = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"eval_tcl","arguments":{"script":"expr 1"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"nope"}"#,
    ];
    let replies: Vec<Json> = msgs
        .iter()
        .filter_map(|m| s.handle(m))
        .map(|r| json::parse(&r).unwrap())
        .collect();
    assert_eq!(replies.len(), 4, "no reply to the notification");
    assert!(s.initialized);
    let ids: Vec<i64> = replies
        .iter()
        .map(|r| r.get("id").unwrap().as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 2, 3, 4]);
    let init = replies[0].get("result").unwrap();
    assert_eq!(
        init.get("protocolVersion").unwrap().as_str(),
        Some("2025-06-18")
    );
    assert!(init.get("capabilities").unwrap().get("tools").is_some());
    assert_eq!(
        init.get("serverInfo")
            .unwrap()
            .get("name")
            .unwrap()
            .as_str(),
        Some("rxcircuit")
    );
    let names: Vec<&str> = replies[1]
        .get("result")
        .unwrap()
        .get("tools")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.get("name").unwrap().as_str().unwrap())
        .collect();
    assert!(names.contains(&"eval_tcl") && names.contains(&"list_servers"));
    let call = replies[2].get("result").unwrap();
    assert_eq!(call.get("isError").unwrap().as_bool(), Some(false));
    assert_eq!(
        call.get("content").unwrap().as_array().unwrap()[0]
            .get("text")
            .unwrap()
            .as_str(),
        Some("1")
    );
    assert_eq!(
        replies[3]
            .get("error")
            .unwrap()
            .get("code")
            .unwrap()
            .as_i64(),
        Some(METHOD_NOT_FOUND)
    );
}

fn code(reply: Option<String>) -> i64 {
    let r = json::parse(&reply.unwrap()).unwrap();
    r.get("error")
        .unwrap()
        .get("code")
        .unwrap()
        .as_i64()
        .unwrap()
}

#[test]
fn protocol_errors() {
    let mut s = Server::new(env());
    assert_eq!(code(s.handle("{not json")), PARSE_ERROR);
    assert_eq!(code(s.handle("")), PARSE_ERROR);
    assert_eq!(code(s.handle("[1,2]")), INVALID_REQUEST);
    assert_eq!(code(s.handle("42")), INVALID_REQUEST);
    assert_eq!(
        code(s.handle(r#"{"id":1,"method":"ping"}"#)),
        INVALID_REQUEST
    );
    assert_eq!(
        code(s.handle(r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#)),
        INVALID_REQUEST
    );
    assert_eq!(
        code(s.handle(r#"{"jsonrpc":"2.0","id":1,"method":7}"#)),
        INVALID_REQUEST
    );
    assert_eq!(
        code(s.handle(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#)),
        INVALID_PARAMS
    );
    assert_eq!(
        code(s.handle(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"no_such_tool"}}"#
        )),
        INVALID_PARAMS
    );
    assert_eq!(
        code(s.handle(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"undo","arguments":[1]}}"#
        )),
        INVALID_PARAMS
    );
    assert_eq!(
        code(s.handle(r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":3}"#)),
        INVALID_PARAMS
    );
    // notifications never get a reply, even unknown ones; client responses neither
    assert_eq!(s.handle(r#"{"jsonrpc":"2.0","method":"nope"}"#), None);
    assert_eq!(
        s.handle(
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#
        ),
        None
    );
    assert_eq!(s.handle(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#), None);
    // ids are echoed exactly
    let r = s
        .handle(r#"{"jsonrpc":"2.0","id":"a\"b","method":"ping"}"#)
        .unwrap();
    assert_eq!(r, r#"{"jsonrpc":"2.0","id":"a\"b","result":{}}"#);
    let r = s
        .handle(r#"{"jsonrpc":"2.0","id":1.50,"method":"ping"}"#)
        .unwrap();
    assert!(r.contains(r#""id":1.50"#), "{r}");
    // an unknown protocol version gets the latest
    let r = s
        .handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#)
        .unwrap();
    assert!(r.contains(PROTOCOL_VERSIONS[0]), "{r}");
    let r = s
        .handle(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#)
        .unwrap();
    assert!(r.contains("2024-11-05"), "{r}");
}

#[test]
fn argument_checking() {
    let mut t = T::new();
    assert!(t
        .err("eval_tcl", none())
        .contains("missing argument 'script'"));
    assert!(t
        .err("eval_tcl", a(&[("script", "expr 1"), ("bogus", "x")]))
        .contains("unknown argument 'bogus'"));
    assert!(t
        .err("eval_tcl", Json::obj([("script", Json::int(3))]))
        .contains("must be a string"));
    assert!(t
        .err(
            "run_function",
            Json::obj([("name", Json::str("Rotate")), ("value", Json::str("15"))])
        )
        .contains("integer"));
    assert!(t
        .err(
            "run_function",
            Json::obj([
                ("name", Json::str("Rotate")),
                ("value", Json::Num("1.5".into()))
            ])
        )
        .contains("integer"));
    assert!(t
        .err("write_netlist", a(&[("format", "verilog")]))
        .contains("must be one of"));
    assert!(t
        .err(
            "search_functions",
            Json::obj([("query", Json::str("zoom")), ("kind", Json::str("x"))])
        )
        .contains("must be one of"));
    // server_id is accepted and ignored where xc_mcp has it
    assert_eq!(
        t.ok(
            "eval_tcl",
            a(&[("script", "expr 2"), ("server_id", "xcircuit-1")])
        ),
        "2"
    );
    assert!(t
        .err(
            "search_functions",
            a(&[("query", "zoom"), ("server_id", "x")])
        )
        .contains("unknown argument"));
}

#[test]
fn tools_list_schemas() {
    let mut t = T::new();
    let r = t.rpc("tools/list", "{}");
    let tools = r
        .get("result")
        .unwrap()
        .get("tools")
        .unwrap()
        .as_array()
        .unwrap();
    let names: Vec<&str> = tools
        .iter()
        .map(|x| x.get("name").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "list_servers",
            "xcircuit_status",
            "eval_tcl",
            "open_file",
            "save_file",
            "export_svg",
            "write_netlist",
            "search_functions",
            "describe_function",
            "run_function",
            "run_menu",
            "list_live",
            "undo",
            "redo",
            "render",
            "export_pdf",
            "run_command",
        ]
    );
    for x in tools {
        assert!(!x.get("description").unwrap().as_str().unwrap().is_empty());
        let s = x.get("inputSchema").unwrap();
        assert_eq!(s.get("type").unwrap().as_str(), Some("object"));
        assert_eq!(
            s.get("additionalProperties").unwrap().as_bool(),
            Some(false)
        );
        let props = s.get("properties").unwrap().as_object().unwrap();
        if let Some(req) = s.get("required") {
            for r in req.as_array().unwrap() {
                let r = r.as_str().unwrap();
                assert!(props.iter().any(|(k, _)| k == r), "{r}");
            }
        }
    }
    let eval = tools
        .iter()
        .find(|x| x.get("name").unwrap().as_str() == Some("eval_tcl"))
        .unwrap();
    let req = eval.get("inputSchema").unwrap().get("required").unwrap();
    assert_eq!(req.to_json(), r#"["script"]"#);
}

// ------------------------------------------------------------------ catalog tools

#[test]
fn search_and_describe() {
    let mut t = T::new();
    let s = t.ok("search_functions", a(&[("query", "zoom")]));
    assert!(s.contains("[function] Zoom In"), "{s}");
    let s = t.ok(
        "search_functions",
        Json::obj([
            ("query", Json::str("read file")),
            ("kind", Json::str("menus")),
            ("limit", Json::int(5)),
        ]),
    );
    assert!(s.contains("File > Read XCircuit File"), "{s}");
    assert!(t
        .ok("search_functions", a(&[("query", "qwertyuiop")]))
        .contains("nothing in the catalog"));
    assert!(t
        .err("search_functions", a(&[("query", ";;")]))
        .contains("empty query"));
    let d = t.ok(
        "describe_function",
        a(&[("name", "rotate"), ("kind", "functions")]),
    );
    assert!(d.contains("\"Rotate\""), "{d}");
    assert!(json::parse(&d).is_ok());
    let d = t.ok(
        "describe_function",
        a(&[("name", "label"), ("kind", "commands")]),
    );
    assert!(d.contains("xcircuit::label"));
    assert!(t
        .err("describe_function", a(&[("name", "rotat")]))
        .contains("did you mean"));
}

// ------------------------------------------------------------------ tools end to end

#[test]
fn tools_end_to_end() {
    let mut t = T::new();
    let text = t.ok("list_servers", none());
    assert!(text.contains("reachable"), "{text}");

    assert_eq!(t.tcl("expr {6 * 7}"), "42");

    // multi-line script; printed output comes back with the result
    let text = t.tcl("puts \"step one\"\nputs stderr \"step two\"\nset x done");
    assert!(text.starts_with("done"), "{text}");
    assert!(
        text.contains("step one") && text.contains("step two"),
        "{text}"
    );

    // Tcl errors are tool errors, and the session survives them
    let e = t.err("eval_tcl", a(&[("script", "no_such_command")]));
    assert!(e.contains("no_such_command"), "{e}");
    assert_eq!(t.tcl("expr 1"), "1");

    // commands that would end the server are refused
    for script in [
        "exit",
        "exit 3",
        "xcircuit::quit",
        "xcircuit::quitnocheck",
        "quit",
        "catch {exit} m; error $m",
    ] {
        let e = t.err("eval_tcl", a(&[("script", script)]));
        assert!(e.contains("disabled for remote clients"), "{script}: {e}");
    }
    for script in [
        "gets stdin",
        "read stdin",
        "chan gets stdin",
        "after 600000",
    ] {
        let e = t.err("eval_tcl", a(&[("script", script)]));
        assert!(e.contains("disabled for remote clients"), "{script}: {e}");
    }
    // the wrapped commands still work on other channels
    let d = scratch("gets");
    let f = d.join("x.txt");
    std::fs::write(&f, "hello\nworld\n").unwrap();
    let r = t.tcl(&format!(
        "set f [open {{{}}}]; set l [gets $f]; append l [read $f]; close $f; after 1; set l",
        f.display()
    ));
    assert_eq!(r, "helloworld\n");

    // file names are passed as data, never evaluated
    let evil_dir = d.join("my dir");
    std::fs::create_dir_all(&evil_dir).unwrap();
    let evil = evil_dir.join("a];set pwned 1;[b.ps");
    std::fs::copy(example("analog1.ps"), &evil).unwrap();
    let evil = evil.to_string_lossy().into_owned();
    let text = t.ok("open_file", a(&[("path", &evil)]));
    assert!(text.starts_with(&format!("loaded {evil}")), "{text}");
    assert_eq!(t.tcl("info exists pwned"), "0");

    let svg = t.ok("export_svg", none());
    assert!(svg.contains("<svg"), "{}", &svg[..svg.len().min(200)]);
    let p = d.join("out.svg").to_string_lossy().into_owned();
    let svg = t.ok("export_svg", a(&[("path", &p)]));
    assert!(svg.starts_with(&format!("SVG written to {p}\n")));
    assert!(std::fs::read_to_string(&p).unwrap().contains("<svg"));

    let status = t.ok("xcircuit_status", none());
    assert!(status.contains("a];set pwned 1;[b"), "{status}");

    let missing = t.err("open_file", a(&[("path", "/no/such/dir/file.ps")]));
    assert!(!missing.is_empty());
}

#[test]
fn netlists() {
    let mut t = T::new();
    t.ok("open_file", a(&[("path", &example("analog1.ps"))]));
    let d = scratch("netlist");
    for fmt in NETLIST_FORMATS_FOR_TEST {
        let p = d.join(format!("out.{fmt}")).to_string_lossy().into_owned();
        let text = t.ok("write_netlist", a(&[("format", fmt), ("path", &p)]));
        assert!(text.contains(&format!("netlist written to {p}")), "{text}");
        assert!(text.contains("--- netlist ---"), "{text}");
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(!body.is_empty());
        assert!(text.ends_with(&body));
    }
    let spice = std::fs::read_to_string(d.join("out.spice")).unwrap();
    assert!(spice.to_lowercase().contains(".end"), "{spice}");
    // a page with nothing to netlist is a tool error
    t.tcl("page reset");
    let e = t.err(
        "write_netlist",
        a(&[
            ("format", "spice"),
            ("path", &d.join("x.spc").to_string_lossy()),
        ]),
    );
    assert!(e.contains("No netlist"), "{e}");
}

const NETLIST_FORMATS_FOR_TEST: [&str; 5] = tools::NETLIST_FORMATS;

#[test]
fn save_and_reload() {
    let mut t = T::new();
    t.ok("open_file", a(&[("path", &example("analog1.ps"))]));
    let d = scratch("save");
    let p = d.join("copy.ps").to_string_lossy().into_owned();
    assert_eq!(
        t.ok("save_file", a(&[("path", &p)])).lines().next(),
        Some(&*format!("saved to {p}"))
    );
    assert!(std::fs::read_to_string(&p).unwrap().starts_with("%!PS"));
    // without a path: to the page's (new) file name
    std::fs::remove_file(&p).unwrap();
    assert!(t.ok("save_file", none()).starts_with("saved"));
    assert!(std::fs::metadata(&p).is_ok());
    t.tcl("page reset");
    t.ok("open_file", a(&[("path", &p)]));
    assert!(t.ok("xcircuit_status", none()).contains("copy"));
}

#[test]
fn undo_and_redo() {
    let mut t = T::new();
    assert_eq!(t.ok("undo", none()), "nothing to undo");
    assert_eq!(t.ok("redo", none()), "nothing to redo");
    t.ok("open_file", a(&[("path", &example("analog1.ps"))]));
    let n0 = t.tcl("llength [object parts]");
    t.tcl("polygon make 2 {0 0} {100 0}");
    let n1 = t.tcl("llength [object parts]");
    assert_ne!(n0, n1);
    assert_eq!(t.ok("undo", none()), "undone");
    assert_eq!(t.tcl("llength [object parts]"), n0);
    assert_eq!(t.ok("redo", none()), "redone");
    assert_eq!(t.tcl("llength [object parts]"), n1);
    // run_function and run_menu changes are undoable too
    let h = t.tcl("polygon make 2 {0 0} {0 100}");
    t.tcl(&format!("deselect; select {h}"));
    let before = t.tcl(&format!("polygon {h} points"));
    t.ok(
        "run_menu",
        a(&[("path", "Edit > Rotate/Flip > Rotate CW 90")]),
    );
    assert_ne!(t.tcl(&format!("polygon {h} points")), before);
    t.ok("undo", none());
    assert_eq!(t.tcl(&format!("polygon {h} points")), before);
}

// ------------------------------------------------------------------ functions and menus

#[test]
fn function_and_menu_tools() {
    let mut t = T::new();
    t.ok("open_file", a(&[("path", &example("analog1.ps"))]));
    let h = t.tcl("polygon make 2 {0 0} {0 100}");
    t.tcl(&format!("deselect; select {h}"));
    let p0 = t.tcl(&format!("polygon {h} points"));
    let text = t.ok(
        "run_function",
        Json::obj([("name", Json::str("Rotate")), ("value", Json::int(90))]),
    );
    assert_eq!(text, "ran function Rotate 90");
    let p1 = t.tcl(&format!("polygon {h} points"));
    assert_ne!(p0, p1);
    let text = t.ok("run_function", a(&[("name", "Zoom In")]));
    assert!(text.starts_with("ran function Zoom In"), "{text}");
    assert!(t
        .err("run_function", a(&[("name", "Rotat")]))
        .contains("not a known function"));

    let text = t.ok(
        "run_menu",
        a(&[("path", "Edit > Rotate/Flip > Flip Horizontal")]),
    );
    assert_eq!(text, "invoked Edit > Rotate/Flip > Flip Horizontal");
    assert_ne!(t.tcl(&format!("polygon {h} points")), p1);
    // spacing and case of the path do not matter
    t.ok("run_menu", a(&[("path", "edit>rotate/flip>flip vertical")]));
    t.ok("run_menu", a(&[("path", "Window > Zoom In")]));
    t.ok("run_menu", a(&[("path", "Window > Full View")]));
    t.tcl("deselect");
    let e = t.err("run_menu", a(&[("path", "Edit > Delete")]));
    assert!(e.contains("nothing is selected"), "{e}");
    let e = t.err("run_menu", a(&[("path", "Edit > Make Box")]));
    assert!(e.contains("needs a window"), "{e}");

    // dialogs: refused without permission; with it, refused because there is no window
    let e = t.err("run_menu", a(&[("path", "File > Read XCircuit File")]));
    assert!(e.contains("opens a dialog"), "{e}");
    let e = t.err(
        "run_menu",
        Json::obj([
            ("path", Json::str("File > Read XCircuit File")),
            ("allow_dialog", Json::Bool(true)),
        ]),
    );
    assert!(e.contains("no window"), "{e}");
    let e = t.err("run_menu", a(&[("path", "Edit > Make User Object")]));
    assert!(e.contains("opens a dialog"), "{e}");
    // Quit and Close Window are always refused
    for p in ["File>Quit", "File > Close Window"] {
        let e = t.err(
            "run_menu",
            Json::obj([("path", Json::str(p)), ("allow_dialog", Json::Bool(true))]),
        );
        assert!(e.contains("refused"), "{p}: {e}");
    }
    let e = t.err("run_menu", a(&[("path", "Window > Nothing Here")]));
    assert!(e.contains("no menu entry"), "{e}");
}

#[test]
fn list_live() {
    let mut t = T::new();
    let text = t.ok("list_live", a(&[("what", "functions")]));
    assert!(text.contains("\nZoom In: "), "{text}");
    assert!(text.contains("\nRotate: "), "{text}");
    let text = t.ok("list_live", a(&[("what", "menus")]));
    assert!(
        text.contains("\nEdit > Rotate/Flip > Flip Horizontal\n"),
        "{text}"
    );
    assert!(text.contains("File > Quit (refused)"), "{text}");
    assert!(
        text.contains("File > Read XCircuit File (opens a dialog)"),
        "{text}"
    );
    let text = t.ok("list_live", a(&[("what", "commands")]));
    assert!(text.contains("::xcircuit::action"), "{text}");
    // a custom binding shows up
    t.tcl("bindkey F5 Redraw");
    let text = t.ok("list_live", a(&[("what", "functions")]));
    let line = text.lines().find(|l| l.starts_with("Redraw: ")).unwrap();
    assert!(line.contains("F5"), "{line}");
    assert!(t
        .err("list_live", a(&[("what", "fonts")]))
        .contains("must be one of"));
}

// ------------------------------------------------------------------ render and PDF

fn image_of(t: &mut T, args: Json) -> rxc_render::Image {
    let p = Json::obj([("name", Json::str("render")), ("arguments", args)]);
    let r = t.rpc("tools/call", &p.to_json());
    let res = r.get("result").unwrap();
    assert_eq!(res.get("isError").unwrap().as_bool(), Some(false), "{r:?}");
    let content = res.get("content").unwrap().as_array().unwrap();
    let img = &content[1];
    assert_eq!(img.get("type").unwrap().as_str(), Some("image"));
    assert_eq!(img.get("mimeType").unwrap().as_str(), Some("image/png"));
    let png = base64::decode(img.get("data").unwrap().as_str().unwrap()).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    rxc_render::decode_png(&png).unwrap()
}

#[test]
fn render_and_pdf() {
    let mut t = T::new();
    t.ok("open_file", a(&[("path", &example("analog1.ps"))]));
    let img = image_of(&mut t, none());
    assert!(img.width > 10 && img.height > 10);
    // something is drawn: not every pixel is white
    assert!(img.data.chunks(4).any(|p| p[0] < 128));
    let img = image_of(&mut t, Json::obj([("width", Json::int(200))]));
    assert_eq!(img.width, 200);
    let img = image_of(
        &mut t,
        Json::obj([("width", Json::int(120)), ("height", Json::int(80))]),
    );
    assert_eq!((img.width, img.height), (120, 80));
    let img = image_of(
        &mut t,
        Json::obj([("page", Json::int(1)), ("dpi", Json::int(20))]),
    );
    assert!(img.width < 400);
    assert!(t
        .err("render", Json::obj([("page", Json::int(300))]))
        .contains("must be between"));
    assert!(t
        .err("render", Json::obj([("page", Json::int(7))]))
        .contains("no page 7"));
    assert!(t
        .err("render", Json::obj([("width", Json::int(0))]))
        .contains("must be between"));
    assert!(t
        .err("render", Json::obj([("dpi", Json::Num("1e9".into()))]))
        .contains("must be between"));
    // rendering is not an undo step
    assert_eq!(t.ok("undo", none()), "undone"); // the load
    assert_eq!(t.ok("undo", none()), "nothing to undo");

    t.ok("open_file", a(&[("path", &example("logic8.ps"))]));
    let d = scratch("pdf");
    let p = d.join("out.pdf").to_string_lossy().into_owned();
    let text = t.ok("export_pdf", a(&[("path", &p)]));
    assert!(text.contains("page(s) 1"), "{text}");
    assert!(std::fs::read(&p).unwrap().starts_with(b"%PDF"));
    let text = t.ok(
        "export_pdf",
        Json::obj([("path", Json::str(&*p)), ("all", Json::Bool(true))]),
    );
    assert!(text.contains("page(s)"), "{text}");
    let e = t.err(
        "export_pdf",
        Json::obj([
            ("path", Json::str(&*p)),
            ("pages", Json::Arr(vec![Json::int(42)])),
        ]),
    );
    assert!(e.contains("no page 42"), "{e}");
}

// ------------------------------------------------------------------ limits

#[test]
fn runaway_scripts_stop() {
    let mut t = T::new();
    t.s.tools.session.script.interp.set_step_limit(Some(10_000));
    let e = t.err("eval_tcl", a(&[("script", "while 1 {}")]));
    assert!(e.contains("limit"), "{e}");
    assert_eq!(t.tcl("expr 3"), "3");
    t.s.tools
        .session
        .script
        .interp
        .set_step_limit(Some(session::STEP_LIMIT));
    // printed output is bounded
    let text = t.tcl("for {set i 0} {$i < 3000} {incr i} {puts [string repeat x 1000]}");
    assert!(text.len() < session::MAX_OUTPUT + 1000, "{}", text.len());
    assert!(text.contains("[output truncated]"));
}

// ------------------------------------------------------------------ stdio

#[test]
fn serve_over_buffers() {
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        "\n\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\r\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"eval_tcl","arguments":{"script":"puts hi; expr 6*7"}}}"#,
        "\n",
        "garbage\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
    )
    .as_bytes()
    .to_vec();
    let mut bytes = input;
    bytes.extend_from_slice(b"\n\xff\xfe\n");
    bytes.extend_from_slice(br#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#);
    let mut out: Vec<u8> = Vec::new();
    serve(std::io::Cursor::new(bytes), &mut out, env()).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<Json> = text.lines().map(|l| json::parse(l).unwrap()).collect();
    assert_eq!(lines.len(), 6, "{text}");
    let ids: Vec<String> = lines
        .iter()
        .map(|l| l.get("id").unwrap().to_json())
        .collect();
    assert_eq!(ids, ["1", "2", "null", "3", "null", "4"]);
    let t = lines[1]
        .get("result")
        .unwrap()
        .get("content")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .get("text")
        .unwrap()
        .as_str()
        .unwrap();
    assert!(t.starts_with("42") && t.contains("hi"), "{t}");
    assert_eq!(
        lines[2].get("error").unwrap().get("code").unwrap().as_i64(),
        Some(PARSE_ERROR)
    );
    assert_eq!(
        lines[4].get("error").unwrap().get("code").unwrap().as_i64(),
        Some(PARSE_ERROR)
    );
}

#[test]
fn long_lines_are_skipped() {
    let mut input = std::io::Cursor::new(b"aaaaaaaaaaaa\nok\nbb".to_vec());
    assert!(read_line(&mut input, 5).unwrap().unwrap().is_err());
    assert_eq!(read_line(&mut input, 5).unwrap().unwrap().unwrap(), "ok");
    assert_eq!(read_line(&mut input, 5).unwrap().unwrap().unwrap(), "bb");
    assert!(read_line(&mut input, 5).unwrap().is_none());
}

// ------------------------------------------------------------------ fuzz

/// xorshift64*: deterministic random numbers for the fuzz tests.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const SEEDS: [&str; 8] = [
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
    r#"{"jsonrpc":"2.0","id":"x","method":"tools/call","params":{"name":"search_functions","arguments":{"query":"rotate é😀","limit":3}}}"#,
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"describe_function","arguments":{"name":"Rotate","kind":"functions"}}}"#,
    r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
    r#"{"jsonrpc":"2.0","id":-4.5e-3,"method":"ping","params":{}}"#,
    r#"[{"a":[1,2,{"b":null}],"c":true,"d":false,"e":"\n\t\\\""}]"#,
    r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_servers","arguments":{}}}"#,
];

const TOKENS: [&str; 16] = [
    "{", "}", "[", "]", ",", ":", "\"", "\\", "\\u", "\\ud800", "null", "-", "0", "1e", "\u{0}",
    "é",
];

fn mutate(r: &mut Rng, s: &str) -> String {
    let mut b: Vec<u8> = s.as_bytes().to_vec();
    for _ in 0..1 + r.below(4) {
        let at = r.below(b.len() + 1);
        match r.below(4) {
            0 if !b.is_empty() => {
                let n = r.below(8).min(b.len() - at.min(b.len()));
                b.drain(at.min(b.len())..at.min(b.len()) + n);
            }
            1 => {
                let t = TOKENS[r.below(TOKENS.len())].as_bytes();
                b.splice(at..at, t.iter().copied());
            }
            2 if at < b.len() => b[at] = r.next() as u8,
            _ => {
                // duplicate a slice (deepens nesting sometimes)
                let from = r.below(b.len() + 1);
                let to = (from + r.below(16)).min(b.len());
                let piece: Vec<u8> = b[from..to].to_vec();
                b.splice(at..at, piece);
            }
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}

#[test]
fn json_fuzz() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut parsed = 0;
    for i in 0..60_000 {
        let seed = SEEDS[i % SEEDS.len()];
        let s = mutate(&mut r, seed);
        if let Ok(v) = json::parse(&s) {
            parsed += 1;
            // whatever parses serializes to JSON that parses back to the same value
            assert_eq!(json::parse(&v.to_json()).unwrap(), v, "{s}");
            assert_eq!(json::parse(&v.to_pretty()).unwrap(), v, "{s}");
        }
    }
    assert!(parsed > 100, "mutations too destructive: {parsed}");
    // random bytes
    for _ in 0..20_000 {
        let n = r.below(64);
        let b: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
        let _ = json::parse(&String::from_utf8_lossy(&b));
    }
    // deep nesting is refused, not a stack overflow
    for open in ["[", "{\"a\":"] {
        let s = open.repeat(100_000);
        assert!(json::parse(&s).is_err());
    }
}

#[test]
fn server_fuzz() {
    // mutated protocol messages: the server answers or stays silent, never panics, and
    // every reply is valid JSON-RPC
    let mut s = Server::new(env());
    let mut r = Rng(0xD1B5_4A32_D192_ED03);
    for i in 0..3_000 {
        let m = mutate(&mut r, SEEDS[i % SEEDS.len()]);
        if let Some(reply) = s.handle(&m) {
            let v = json::parse(&reply).unwrap();
            assert_eq!(v.get("jsonrpc").unwrap().as_str(), Some("2.0"));
            assert!(v.get("result").is_some() != v.get("error").is_some());
        }
    }
}

#[test]
fn saving_and_loading_that_fail_are_errors() {
    let d = scratch("audit-files");
    let mut t = T::new();
    let (_, err) = t.call("open_file", a(&[("path", &example("analog1.ps"))]));
    assert!(!err);
    let missing = d.join("no").join("x.ps").to_string_lossy().into_owned();
    let (text, err) = t.call("save_file", a(&[("path", &missing)]));
    assert!(err, "{text}");
    let bad = d.join("bad.ps");
    std::fs::write(&bad, "not a drawing\n").unwrap();
    let (text, err) = t.call("open_file", a(&[("path", &bad.to_string_lossy())]));
    assert!(err, "{text}");
}

#[test]
fn the_sleep_limit_has_no_way_round() {
    let mut t = T::new();
    for script in [
        "after 0x3A98",
        "::rxc_mcp::after 15000",
        "gets stdin",
        "::gets stdin",
    ] {
        let start = std::time::Instant::now();
        let (text, err) = t.call("eval_tcl", a(&[("script", script)]));
        assert!(err, "{script}: {text}");
        assert!(start.elapsed().as_secs() < 5, "{script}");
    }
}

#[test]
fn menu_entries_of_the_window_and_the_catalog() {
    let mut t = T::new();
    for path in [
        "File > Load Dependencies",
        "Options > Grid > Grid On/Off",
        "Options > Grid > Double Snap",
        "Options > Grid > Units > Centimeters",
    ] {
        let (text, err) = t.call("run_menu", a(&[("path", path)]));
        assert!(!err, "{path}: {text}");
    }
    for path in [
        "Text > Parameterize",
        "Text > Modify Text...",
        "Options > Elements > Color > Add New Color",
        "Options > Show/Hide Toolbar",
        "File > Terminal > Shell",
    ] {
        let (text, err) = t.call("run_menu", a(&[("path", path)]));
        assert!(err && text.contains("needs a window"), "{path}: {text}");
    }
    for path in ["Options > Help!", "Netlist > Unhighlight Connectivity"] {
        let (text, _) = t.call("run_menu", a(&[("path", path)]));
        assert!(!text.contains("no menu entry"), "{path}: {text}");
    }
}

#[test]
fn catalog_keyboard_keys_are_bound() {
    let mut t = T::new();
    let cat = catalog::Catalog::embedded().unwrap();
    for name in [
        "Push",
        "Pop",
        "Move",
        "Sim",
        "SPICE",
        "PCB",
        "SPICE Flat",
        "Pan",
    ] {
        let script = format!("xcircuit::bindkey -func {{{name}}}");
        let (live, _) = t.call("eval_tcl", a(&[("script", &script)]));
        for key in cat.find(name, None).unwrap().list("keys") {
            let key = key.split(' ').next().unwrap().replace('+', "_");
            if !key.contains("Mouse") {
                assert!(live.contains(&key), "{name}: {key} not in {live}");
            }
        }
    }
}

#[test]
fn a_netlist_menu_on_a_library_page_says_why() {
    let mut t = T::new();
    for path in ["Window > Next Library", "Netlist > Write SPICE netlist"] {
        let (text, err) = t.call("run_menu", a(&[("path", path)]));
        assert_eq!(err, path.starts_with("Netlist"), "{path}: {text}");
        if err {
            assert!(text.contains("library page"), "{text}");
        }
    }
}
