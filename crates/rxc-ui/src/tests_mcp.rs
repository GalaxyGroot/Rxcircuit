// SPDX-License-Identifier: MIT
//! A client of an open window: the connection (token, one client, stop), and the tools on
//! the window's own drawing.

use crate::core::Core;
use crate::dialogs::Dialog;
use crate::mcp;
use eframe::egui;
use rxc_engine::Env;
use rxc_mcp::json::{self, Json};
use rxc_mcp::tcp::connect;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn core() -> Core {
    let env = Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    Core::new(env, None)
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rxc-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn args(kv: &[(&str, &str)]) -> Json {
    Json::obj(kv.iter().map(|(k, v)| (*k, Json::str(*v))))
}

fn text(r: rxc_mcp::tools::ToolResult) -> Result<String, String> {
    r.map(|c| match c.first() {
        Some(rxc_mcp::tools::Content::Text(t)) => t.clone(),
        _ => String::new(),
    })
}

fn tool(c: &mut Core, name: &str, kv: &[(&str, &str)]) -> Result<String, String> {
    text(c.tool_call(name, &args(kv)))
}

/// Ask over the connection.
fn ask(s: &mut TcpStream, r: &mut impl BufRead, name: &str, args: Json) -> (String, bool) {
    let p = Json::obj([("name", Json::str(name)), ("arguments", args)]).to_json();
    writeln!(
        s,
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{p}}}"#
    )
    .unwrap();
    let mut l = String::new();
    r.read_line(&mut l).unwrap();
    let j = json::parse(&l).unwrap();
    let res = j.get("result").unwrap_or_else(|| panic!("{l}"));
    let t = res.get("content").unwrap().as_array().unwrap()[0]
        .get("text")
        .and_then(Json::as_str)
        .unwrap_or("")
        .to_string();
    (t, res.get("isError").and_then(Json::as_bool).unwrap())
}

/// Run the window's part until `client` is done.
fn while_client<T: Send + 'static>(c: &mut Core, client: impl FnOnce() -> T + Send + 'static) -> T {
    let ctx = egui::Context::default();
    let t = std::thread::spawn(client);
    while !t.is_finished() {
        mcp::run(&ctx, c);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    t.join().unwrap()
}

#[test]
fn a_client_draws_in_the_window() {
    let dir = scratch("draw");
    let mut c = core();
    c.mcp.start(0, Some(dir.clone()), || {}).unwrap();
    let d = dir.clone();
    while_client(&mut c, move || {
        let mut s = connect(&d, None).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let script = args(&[(
            "script",
            "puts hello; polygon make box {0 0} {160 96}; llength [select]",
        )]);
        let (t, e) = ask(&mut s, &mut r, "eval_tcl", script);
        assert!(!e, "{t}");
        assert!(t.contains("hello"), "{t}");
        let (t, _) = ask(&mut s, &mut r, "xcircuit_status", Json::obj::<&str>([]));
        assert!(t.contains("the open window"), "{t}");
        assert!(t.contains("1 undo step"), "{t}");
    });
}

#[test]
fn only_with_the_token_and_one_at_a_time() {
    let dir = scratch("token");
    let mut c = core();
    c.mcp.start(0, Some(dir.clone()), || {}).unwrap();
    let port = c.mcp.port().unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(b"wrong\n").unwrap();
    let mut t = String::new();
    s.read_to_string(&mut t).unwrap();
    assert_eq!(t, "error: bad token\n");
    let one = connect(&dir, None).unwrap();
    let two = connect(&dir, None).unwrap_err();
    assert!(two.contains("another client"), "{two}");
    assert!(connect(&dir, Some("rxcircuit-0")).is_err());
    // a second server cannot take the port
    let mut other = core();
    let e = other
        .mcp
        .start(port, Some(scratch("token2")), || {})
        .unwrap_err();
    assert!(e.contains("in use"), "{e}");
    // stopping disconnects the client and deletes the file
    c.mcp.stop();
    assert!(matches!((&one).read(&mut [0u8; 8]), Ok(0) | Err(_)));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let e = connect(&dir, None).unwrap_err();
    assert!(e.contains("--mcp-serve"), "{e}");
}

/// A file of a window that is gone is not used, and removed.
#[test]
fn a_left_over_file_is_skipped() {
    let dir = scratch("stale");
    let mut c = core();
    c.mcp.start(0, Some(dir.clone()), || {}).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let stale = dir.join("rxcircuit-1.json");
    let body = format!(r#"{{"server_id":"rxcircuit-1","port":{dead},"token":"x"}}"#);
    std::fs::write(&stale, body).unwrap();
    assert!(connect(&dir, None).is_ok());
    assert!(!stale.exists());
}

#[test]
fn the_window_is_not_closed_and_works_as_before() {
    let mut c = core();
    for s in [
        "quit",
        "exit",
        "xcircuit::quitnocheck",
        "xcircuit::closewindow",
    ] {
        let e = tool(&mut c, "eval_tcl", &[("script", s)]).unwrap_err();
        assert!(e.contains("disabled"), "{s}: {e}");
    }
    let _ = tool(&mut c, "run_function", &[("name", "Exit")]);
    let e = tool(&mut c, "run_menu", &[("path", "File > Quit")]).unwrap_err();
    assert!(e.contains("refused"), "{e}");
    assert!(!c.quit && c.dialogs.is_empty());
    // the user's own commands are back
    c.eval("puts mine").unwrap();
    assert!(c.console.lines.iter().any(|l| l.1.contains("mine")));
    c.eval("quit").unwrap();
    assert!(c.quit);
}

#[test]
fn menus_and_zoom_act_on_the_window() {
    let mut c = core();
    tool(
        &mut c,
        "eval_tcl",
        &[("script", "polygon make box {0 0} {160 96}")],
    )
    .unwrap();
    let z = c.view.scale;
    tool(&mut c, "eval_tcl", &[("script", "zoom 2")]).unwrap();
    assert!((c.view.scale / z - 2.0).abs() < 1e-6);
    let grid = |c: &Core| c.script.engine.borrow().settings.grid_dots;
    tool(&mut c, "run_menu", &[("path", crate::menus::GRID_DOT)]).unwrap();
    assert!(grid(&c));
    // a dialog only when asked for
    let save = "File > Format Page Output";
    let e = tool(&mut c, "run_menu", &[("path", save)]).unwrap_err();
    assert!(e.contains("allow_dialog"), "{e}");
    assert!(c.dialogs.is_empty());
    let a = Json::obj([
        ("path", Json::str(save)),
        ("allow_dialog", Json::Bool(true)),
    ]);
    text(c.tool_call("run_menu", &a)).unwrap();
    assert!(matches!(
        c.dialogs.first(),
        Some(Dialog::File(_) | Dialog::Prompt(_))
    ));
}

#[test]
fn opening_a_file_does_not_lose_changes() {
    let file = root().join("reference/corpus/examples/analog1.ps");
    let file = Path::new(&file).to_string_lossy().into_owned();
    let mut c = core();
    tool(
        &mut c,
        "eval_tcl",
        &[("script", "polygon make box {0 0} {160 96}")],
    )
    .unwrap();
    let e = tool(&mut c, "open_file", &[("path", &file)]).unwrap_err();
    assert!(e.contains("unsaved"), "{e}");
    let a = Json::obj([("path", Json::str(&file)), ("replace", Json::Bool(true))]);
    let t = text(c.tool_call("open_file", &a)).unwrap();
    assert!(t.contains("loaded"), "{t}");
    assert!(c.bbox().unwrap().w > 200.0);
    let t = tool(&mut c, "write_netlist", &[("format", "bad")]).unwrap_err();
    assert!(!t.is_empty());
}
