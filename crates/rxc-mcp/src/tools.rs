// SPDX-License-Identifier: MIT
//! The MCP tools: the 14 tools of `xc_mcp/xcircuit_mcp.py` (same names, arguments and
//! replies where they apply) on the in-process session, plus `render` (a page as a PNG
//! image for the model), `export_pdf` and `run_command` (any `rxcircuit` command line). In a
//! window the session works on the window's script ([`Session::lend`]); the window itself
//! runs the menus ([`menu_for_window`]) and takes the [`WINDOW_IMAGE`].

use crate::base64;
use crate::catalog::{summary_line, Catalog, KINDS};
use crate::command;
use crate::json::Json;
use crate::session::{Evaluated, Session};
use rxc_engine::keys;
use std::path::Path;
use std::time::Duration;

/// Server name reported by `initialize`.
pub const SERVER_NAME: &str = "rxcircuit";
/// Larger SVGs and netlists are written to a file and not returned inline.
pub const MAX_RETURN_BYTES: usize = 1_000_000;
/// Netlist formats (`xc_mcp` NETLIST_FORMATS).
pub const NETLIST_FORMATS: [&str; 5] = ["spice", "flatspice", "sim", "flatsim", "pcb"];
/// `list_live` choices.
pub const LIVE_KINDS: [&str; 3] = ["commands", "functions", "menus"];
/// Largest `render` width or height, in pixels.
pub const MAX_RENDER_DIM: i64 = 4096;
/// `render` resolution limits (dots per inch).
pub const DPI_RANGE: (f64, f64) = (10.0, 600.0);
/// Longest string argument accepted (scripts included), in bytes.
pub const MAX_ARG_BYTES: usize = 4 * 1024 * 1024;

/// The tool that runs a command line, and (in a window only) the one that takes a picture.
pub const RUN_COMMAND: &str = "run_command";
pub const WINDOW_IMAGE: &str = "window_image";

/// One item of a tool result's `content` array.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    /// Base64 image data and MIME type.
    Image {
        data: String,
        mime: &'static str,
    },
}

impl Content {
    pub fn to_json(&self) -> Json {
        match self {
            Content::Text(t) => Json::obj([("type", Json::str("text")), ("text", Json::str(t))]),
            Content::Image { data, mime } => Json::obj([
                ("type", Json::str("image")),
                ("data", Json::str(data.clone())),
                ("mimeType", Json::str(*mime)),
            ]),
        }
    }
}

pub type ToolResult = Result<Vec<Content>, String>;

fn text(s: impl Into<String>) -> ToolResult {
    Ok(vec![Content::Text(s.into())])
}

// ------------------------------------------------------------------ schemas

fn prop(ty: &str, desc: &str) -> Json {
    Json::obj([("type", Json::str(ty)), ("description", Json::str(desc))])
}

fn enum_prop(values: &[&str], desc: &str) -> Json {
    Json::obj([
        ("type", Json::str("string")),
        (
            "enum",
            Json::Arr(values.iter().map(|v| Json::str(*v)).collect()),
        ),
        ("description", Json::str(desc)),
    ])
}

fn int_prop(desc: &str, min: i64, max: i64) -> Json {
    Json::obj([
        ("type", Json::str("integer")),
        ("minimum", Json::int(min)),
        ("maximum", Json::int(max)),
        ("description", Json::str(desc)),
    ])
}

const SERVER_ID_DESC: &str =
    "accepted for compatibility with xc_mcp and ignored: Rxcircuit runs one in-process session";

/// A tool definition.
pub struct ToolDef {
    pub name: &'static str,
    pub description: String,
    /// `(name, schema)` of each argument.
    pub props: Vec<(&'static str, Json)>,
    pub required: Vec<&'static str>,
    /// Takes the optional `server_id` of xc_mcp.
    pub server_id: bool,
}

impl ToolDef {
    pub fn schema(&self) -> Json {
        let mut props: Vec<(String, Json)> = self
            .props
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        if self.server_id {
            props.push(("server_id".into(), prop("string", SERVER_ID_DESC)));
        }
        let mut s = vec![
            ("type".to_string(), Json::str("object")),
            ("properties".to_string(), Json::Obj(props)),
            ("additionalProperties".to_string(), Json::Bool(false)),
        ];
        if !self.required.is_empty() {
            s.push((
                "required".to_string(),
                Json::Arr(self.required.iter().map(|r| Json::str(*r)).collect()),
            ));
        }
        Json::Obj(s)
    }

    pub fn to_json(&self) -> Json {
        Json::obj([
            ("name", Json::str(self.name)),
            ("description", Json::str(self.description.clone())),
            ("inputSchema", self.schema()),
        ])
    }

    fn allows(&self, key: &str) -> bool {
        (self.server_id && key == "server_id") || self.props.iter().any(|(k, _)| *k == key)
    }
}

const EVAL_DESCRIPTION: &str =
    "Run a Tcl script in Rxcircuit and return its result and printed output.
The script runs in Rxcircuit's own interpreter (rxc-tcl, pure Rust) on the document this server
holds; every change can be undone with xcircuit::undo (or the undo tool). Multi-line scripts
are fine. Useful xcircuit:: commands: page (load, save, make, reset, filename, goto), library,
instance (make <object> {x y}), polygon, label, arc, spline, path, select, deselect, delete,
copy, move {dx dy}, rotate, flip, parameter, color, border, fill, zoom, pan, netlist, svg,
undo, redo, refresh, config. There is no window: commands that need the pointer or a dialog
report an error. exit, xcircuit::quit and reading stdin are disabled; exec and sockets are off.";

const EVAL_IN_WINDOW: &str =
    "Run a Tcl script in the open Rxcircuit window and return its result and printed output.
The script runs in the window's own interpreter (rxc-tcl, pure Rust) on the drawing the user
sees; every change shows at once and can be undone with xcircuit::undo (or the undo tool).
Multi-line scripts are fine. Useful xcircuit:: commands: page (load, save, make, reset,
filename, goto), library, instance (make <object> {x y}), polygon, label, arc, spline, path,
select, deselect, delete, copy, move {dx dy}, rotate, flip, parameter, color, border, fill,
zoom (in, out, view, factor), pan, netlist, svg, undo, redo, refresh, config. prompt... commands
open a dialog for the user. exit, xcircuit::quit and reading stdin are disabled; exec and
sockets are off.";

/// All tools, in `tools/list` order.
pub fn tool_defs() -> Vec<ToolDef> {
    let t =
        |name, description: &str, props: Vec<(&'static str, Json)>, required, server_id| ToolDef {
            name,
            description: description.to_string(),
            props,
            required,
            server_id,
        };
    vec![
        t(
            "list_servers",
            "List the Rxcircuit sessions this MCP server offers (one, in-process).",
            vec![],
            vec![],
            false,
        ),
        t(
            "xcircuit_status",
            "Check the Rxcircuit session and report the current page and its file name.",
            vec![],
            vec![],
            true,
        ),
        t(
            "eval_tcl",
            EVAL_DESCRIPTION,
            vec![("script", prop("string", "Tcl script to run"))],
            vec!["script"],
            true,
        ),
        t(
            "open_file",
            "Load an XCircuit file (.ps) into the current page. Use an absolute path.",
            vec![("path", prop("string", "absolute path"))],
            vec!["path"],
            true,
        ),
        t(
            "save_file",
            "Save the current page. Without a path it is saved to its current file name.",
            vec![("path", prop("string", "absolute path (optional)"))],
            vec![],
            true,
        ),
        t(
            "export_svg",
            "Export the current page as SVG and return the SVG text (to inspect the drawing). Optionally also keep it at an absolute path.",
            vec![("path", prop("string", "absolute .svg path (optional)"))],
            vec![],
            true,
        ),
        t(
            "write_netlist",
            "Write a netlist of the current page. XCircuit names the file after the page (or give a path); the reply contains the file name, XCircuit's messages and the netlist text.",
            vec![
                ("format", enum_prop(&NETLIST_FORMATS, "netlist format")),
                ("path", prop("string", "absolute output path (optional; default: XCircuit's file name)")),
            ],
            vec!["format"],
            true,
        ),
        t(
            "search_functions",
            "Search the catalog of everything XCircuit can do: xcircuit:: Tcl commands, key-binding functions (Rotate, Delete, Zoom In, ...), menu entries and Tcl procedures. Use this first to find how to do something, then describe_function for details.",
            vec![
                ("query", prop("string", "words to look for, e.g. 'rotate', 'netlist spice', 'read file'")),
                ("kind", enum_prop(&KINDS, "limit to one kind (optional)")),
                ("limit", int_prop("maximum results (default 20)", 1, 100)),
            ],
            vec!["query"],
            false,
        ),
        t(
            "describe_function",
            "Full catalog entry for a command, function, menu entry or procedure: usage, options, default keys, what it runs, and which tool runs it.",
            vec![
                ("name", prop("string", "e.g. 'xcircuit::label', 'Rotate', 'File > Read XCircuit File'")),
                ("kind", enum_prop(&KINDS, "limit to one kind (optional)")),
            ],
            vec!["name"],
            false,
        ),
        t(
            "run_function",
            "Run a key-binding function by name, as if its key were pressed (xcircuit::action). Functions act on the selection; without a window, functions that need the pointer or an interactive mode do nothing. Find names with search_functions.",
            vec![
                ("name", prop("string", "function name, e.g. 'Rotate'")),
                ("value", int_prop("argument, e.g. degrees for Rotate (optional)", -32768, 32767)),
            ],
            vec!["name"],
            true,
        ),
        t(
            "run_menu",
            "Invoke a menu entry by its path, e.g. 'Edit > Rotate/Flip > Flip Horizontal'. Entries that open a dialog are refused unless allow_dialog is true (Rxcircuit has no window yet, so they are then refused too, with the commands to use instead). Quit and Close Window are refused.",
            vec![
                ("path", prop("string", "menu path with ' > ' separators")),
                ("allow_dialog", prop("boolean", "open a dialog for the user (default false)")),
            ],
            vec!["path"],
            true,
        ),
        t(
            "list_live",
            "What the Rxcircuit session has now: all xcircuit:: commands, all key-binding functions with their current keys (including custom bindings made with bindkey), or all menu entries with whether they can run without a window.",
            vec![("what", enum_prop(&LIVE_KINDS, "what to list"))],
            vec!["what"],
            true,
        ),
        t("undo", "Undo the last change.", vec![], vec![], true),
        t("redo", "Redo the last undone change.", vec![], vec![], true),
        t(
            "render",
            "Render a page to a PNG image and return it, to look at the drawing. Default: the current page at 100 dpi.",
            vec![
                ("page", int_prop("page number, 1-based (optional; default: the current page)", 1, 255)),
                ("width", int_prop("image width in pixels (optional)", 1, MAX_RENDER_DIM)),
                ("height", int_prop("image height in pixels (optional)", 1, MAX_RENDER_DIM)),
                ("dpi", Json::obj([
                    ("type", Json::str("number")),
                    ("minimum", Json::num(DPI_RANGE.0)),
                    ("maximum", Json::num(DPI_RANGE.1)),
                    ("description", Json::str("resolution for the default size (optional; default 100)")),
                ])),
            ],
            vec![],
            true,
        ),
        t(
            "export_pdf",
            "Export pages as a PDF file at an absolute path. Default: the current page.",
            vec![
                ("path", prop("string", "absolute .pdf path")),
                ("pages", Json::obj([
                    ("type", Json::str("array")),
                    ("items", Json::obj([("type", Json::str("integer")), ("minimum", Json::int(1))])),
                    ("description", Json::str("page numbers, 1-based (optional; default: the current page)")),
                ])),
                ("all", prop("boolean", "export every page that has something on it (optional)")),
            ],
            vec!["path"],
            true,
        ),
        t(
            RUN_COMMAND,
            "Run an rxcircuit command line as its own process and return its output: info, save, netlist, convert, svg, png, pdf, run (a Tcl script file), eval, gui (opens a window), reference, help, version. Start with args [\"help\"] or [\"help\", \"netlist\"]. It works on files, not on the open document: save_file first to see your changes in it.",
            vec![
                ("args", Json::obj([
                    ("type", Json::str("array")),
                    ("items", Json::obj([("type", Json::str("string"))])),
                    ("description", Json::str("the words after `rxcircuit`, e.g. [\"netlist\", \"amp.ps\", \"spice\", \"-\"]")),
                ])),
                ("dir", prop("string", "folder to run in, an absolute path (optional; default: the server's)")),
                ("timeout", int_prop("seconds it may take (optional; default 120)", 1, command::TIMEOUT.1)),
            ],
            vec!["args"],
            false,
        ),
    ]
}

/// The tools of an open window: those above, on the drawing the user sees, and a picture
/// of the window.
pub fn window_defs() -> Vec<ToolDef> {
    let mut v = tool_defs();
    for d in &mut v {
        if d.name == "open_file" {
            d.props.push((
                "replace",
                prop(
                    "boolean",
                    "open it although the current page has unsaved changes, which are lost (default false)",
                ),
            ));
        }
        let new = match d.name {
            "list_servers" => "The Rxcircuit window this server is in.",
            "xcircuit_status" => {
                "Check the Rxcircuit window and report the current page and its file name."
            }
            "eval_tcl" => EVAL_IN_WINDOW,
            "run_function" => {
                "Run a key-binding function by name, as if its key were pressed (xcircuit::action). Functions act on the selection; one that needs the pointer starts at its last position. Find names with search_functions."
            }
            "run_menu" => {
                "Invoke a menu entry of the window by its path, e.g. 'Edit > Rotate/Flip > Flip Horizontal'. Entries that open a dialog are refused unless allow_dialog is true: the dialog then opens for the user to answer. Quit and Close Window are refused."
            }
            "list_live" => {
                "What the Rxcircuit window has now: all xcircuit:: commands, all key-binding functions with their current keys (including the user's own), or all menu entries."
            }
            _ => continue,
        };
        d.description = new.to_string();
    }
    v.push(ToolDef {
        name: WINDOW_IMAGE,
        description: "A picture (PNG) of the whole Rxcircuit window as the user sees it: menus, toolbar, the visible part of the drawing, status line. Dialogs and the console are windows of their own and are not in it. Use render for a whole page.".into(),
        props: vec![],
        required: vec![],
        server_id: false,
    });
    v
}

/// The `run_command` tool. `cancelled` is asked while the command runs.
pub fn run_command(a: &Args, cancelled: &dyn Fn() -> bool) -> ToolResult {
    let mut args = Vec::new();
    for w in a.get("args").and_then(Json::as_array).unwrap_or_default() {
        match w.as_str() {
            Some(s) if s.len() <= MAX_ARG_BYTES && !s.contains('\0') => args.push(s.to_string()),
            _ => return Err("'args' must be an array of strings".into()),
        }
    }
    if args.is_empty() {
        return Err("'args' must be a list of words, e.g. [\"help\"]".into());
    }
    let dir = a.opt_str("dir")?.filter(|d| !d.is_empty()).map(Path::new);
    if dir.is_some_and(|d| !d.is_absolute()) {
        return Err("'dir' must be an absolute path".into());
    }
    let seconds = a
        .opt_int("timeout", 1, command::TIMEOUT.1)?
        .unwrap_or(command::TIMEOUT.0);
    let program = command::program().ok_or("cannot find the rxcircuit program")?;
    let limit = Duration::from_secs(seconds.unsigned_abs());
    text(command::run(&program, &args, dir, limit, cancelled)?)
}

/// `run_menu` in a window: the menu path to run there, or why it is refused.
pub fn menu_for_window(args: &Json) -> Result<String, String> {
    let defs = tool_defs();
    let def = defs
        .iter()
        .find(|d| d.name == "run_menu")
        .ok_or("no run_menu tool")?;
    let a = Args::check(def, args)?;
    let path = menu_path(a.str("path")?);
    let cat = Catalog::embedded()?;
    let known = renamed(&path);
    let entry = cat.find(&known, Some(2));
    let tcl = entry.and_then(|e| e.field("tcl")).unwrap_or("");
    let name = entry.map_or(path.as_str(), |e| e.name.as_str());
    let last = name.rsplit(" > ").next().unwrap_or("").to_lowercase();
    if menu_refused(tcl) || matches!(last.as_str(), "quit" | "exit" | "close window") {
        return Err(format!(
            "{name} would close Rxcircuit or a window: refused for remote clients"
        ));
    }
    let dialog = entry.is_some_and(|e| e.flag("opens_dialog"))
        || path.ends_with("...")
        || DIALOG_TOOLBAR.iter().any(|(p, _)| *p == name);
    if dialog && a.opt_bool("allow_dialog")? != Some(true) {
        return Err(format!(
            "{name} opens a dialog that waits for the user. Use eval_tcl with the underlying commands instead (describe_function shows them), or call run_menu with allow_dialog=true to open the dialog for the user."
        ));
    }
    Ok(entry.map_or(path.clone(), |e| e.name.clone()))
}

/// A menu path with its separators as in the catalog.
fn menu_path(raw: &str) -> String {
    raw.split('>')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" > ")
}

/// The catalog's name of a menu entry the window calls something else.
fn renamed(path: &str) -> String {
    RENAMED
        .iter()
        .find(|(w, _)| *w == path)
        .map_or(path, |(_, c)| c)
        .to_string()
}

// ------------------------------------------------------------------ arguments

/// The `arguments` of a tools/call, checked against the tool's schema.
pub struct Args<'a> {
    obj: &'a [(String, Json)],
}

impl<'a> Args<'a> {
    pub fn check(def: &ToolDef, args: &'a Json) -> Result<Args<'a>, String> {
        let obj: &[(String, Json)] = match args {
            Json::Null => &[],
            Json::Obj(m) => m,
            _ => return Err("'arguments' must be an object".into()),
        };
        for (k, _) in obj {
            if !def.allows(k) {
                return Err(format!("{}: unknown argument '{k}'", def.name));
            }
        }
        for r in &def.required {
            if !obj.iter().any(|(k, v)| k == r && *v != Json::Null) {
                return Err(format!("{}: missing argument '{r}'", def.name));
            }
        }
        Ok(Args { obj })
    }

    fn get(&self, k: &str) -> Option<&'a Json> {
        self.obj
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v)
            .filter(|v| **v != Json::Null)
    }

    /// A non-empty string argument.
    pub fn str(&self, k: &str) -> Result<&'a str, String> {
        match self.opt_str(k)? {
            Some(s) if !s.is_empty() => Ok(s),
            _ => Err(format!("'{k}' must be a non-empty string")),
        }
    }

    pub fn opt_str(&self, k: &str) -> Result<Option<&'a str>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Json::Str(s)) if s.len() <= MAX_ARG_BYTES => Ok(Some(s)),
            Some(Json::Str(_)) => Err(format!("'{k}' is too long")),
            Some(_) => Err(format!("'{k}' must be a string")),
        }
    }

    pub fn opt_bool(&self, k: &str) -> Result<Option<bool>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(Json::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(format!("'{k}' must be a boolean")),
        }
    }

    pub fn opt_int(&self, k: &str, min: i64, max: i64) -> Result<Option<i64>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => match v.as_i64() {
                Some(i) if (min..=max).contains(&i) => Ok(Some(i)),
                Some(_) => Err(format!("'{k}' must be between {min} and {max}")),
                None => Err(format!("'{k}' must be an integer")),
            },
        }
    }

    pub fn opt_num(&self, k: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => match v.as_f64() {
                Some(x) if x >= min && x <= max => Ok(Some(x)),
                Some(_) => Err(format!("'{k}' must be between {min} and {max}")),
                None => Err(format!("'{k}' must be a number")),
            },
        }
    }

    pub fn opt_enum(&self, k: &str, values: &[&str]) -> Result<Option<usize>, String> {
        match self.opt_str(k)? {
            None => Ok(None),
            Some(s) => values
                .iter()
                .position(|v| *v == s)
                .map(Some)
                .ok_or_else(|| format!("'{k}' must be one of {}", values.join(", "))),
        }
    }
}

// ------------------------------------------------------------------ helpers

fn with_output(text: &str, output: &str) -> String {
    if output.trim().is_empty() {
        text.to_string()
    } else {
        format!("{text}\n--- XCircuit output ---\n{}", output.trim_end())
    }
}

/// The reply of a script: the result (or `done`) with the printed output; errors are tool
/// errors that include the output.
fn reply(ev: Evaluated, done: Option<String>) -> ToolResult {
    if ev.ok {
        text(with_output(&done.unwrap_or(ev.result), &ev.output))
    } else {
        Err(with_output(&ev.result, &ev.output))
    }
}

/// The session's id (`xcircuit-<pid>` in xc_mcp).
pub fn session_id() -> String {
    format!("rxcircuit-{}", std::process::id())
}

/// The history lengths: undo and redo steps.
type History = (usize, usize);

/// Changes recorded, `undo`/`redo` history lengths, the selection and the page: a summary of state used to
/// tell whether a function changed anything.
fn state(s: &Session) -> Option<(u64, History, Vec<usize>, usize, usize)> {
    let e = s.script.engine.try_borrow().ok()?;
    Some((
        e.changes_recorded(),
        e.history_len(),
        e.sel.clone(),
        e.doc.page,
        e.stack.len(),
    ))
}

/// 1-based numbers of the pages that exist.
fn page_numbers(s: &mut Session) -> Vec<usize> {
    s.with_engine(|e, _| e.page_list())
        .unwrap_or_default()
        .into_iter()
        .map(|p| p + 1)
        .collect()
}

fn page_list_text(pages: &[usize]) -> String {
    pages
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// File name XCircuit's `svg` command uses: the extension replaced by `.svg`.
fn svg_name(src: &str) -> String {
    let base_at = src.rfind(['/', '\\']).map(|p| p + 1).unwrap_or(0);
    match src.get(base_at..).and_then(|b| b.rfind('.')) {
        Some(d) => format!("{}svg", src.get(..base_at + d + 1).unwrap_or("")),
        None => format!("{src}.svg"),
    }
}

const BUSY: &str = "the engine is busy";

// ------------------------------------------------------------------ the tools

/// State shared by the tools.
pub struct Tools {
    pub session: Session,
    pub catalog: Result<Catalog, String>,
    pub defs: Vec<ToolDef>,
}

impl Tools {
    pub fn new(session: Session) -> Tools {
        Tools {
            session,
            catalog: Catalog::embedded(),
            defs: tool_defs(),
        }
    }

    fn catalog(&self) -> Result<&Catalog, String> {
        self.catalog.as_ref().map_err(|e| e.clone())
    }

    /// Run tool `name`. `None` for an unknown tool; `Err` text for a tool error.
    pub fn call(&mut self, name: &str, args: &Json) -> Option<ToolResult> {
        let pos = self.defs.iter().position(|d| d.name == name)?;
        let def = self.defs.get(pos)?;
        let a = match Args::check(def, args) {
            Ok(a) => a,
            Err(e) => return Some(Err(e)),
        };
        Some(match name {
            "list_servers" => self.list_servers(),
            "xcircuit_status" => self.status(),
            "eval_tcl" => self.eval_tcl(&a),
            "open_file" => self.open_file(&a),
            "save_file" => self.save_file(&a),
            "export_svg" => self.export_svg(&a),
            "write_netlist" => self.write_netlist(&a),
            "search_functions" => self.search(&a),
            "describe_function" => self.describe(&a),
            "run_function" => self.run_function(&a),
            "run_menu" => self.run_menu(&a),
            "list_live" => self.list_live(&a),
            "undo" => self.undo_redo(true),
            "redo" => self.undo_redo(false),
            "render" => self.render(&a),
            "export_pdf" => self.export_pdf(&a),
            RUN_COMMAND => run_command(&a, &|| false),
            _ => Err(format!("tool {name} is not implemented")),
        })
    }

    fn current_file(&mut self) -> String {
        let ev = self.session.call(&["xcircuit::page", "filename"]);
        if ev.ok && !ev.result.is_empty() {
            ev.result
        } else {
            "(no file name)".into()
        }
    }

    fn page_summary(&mut self) -> String {
        let cur = self.session.with_engine(|e, _| e.doc.page + 1).unwrap_or(0);
        let pages = page_numbers(&mut self.session);
        let file = self.current_file();
        format!(
            "page {cur} (pages in use: {}), file {file}",
            if pages.is_empty() {
                "none".to_string()
            } else {
                page_list_text(&pages)
            }
        )
    }

    fn list_servers(&mut self) -> ToolResult {
        let summary = self.page_summary();
        let what = if self.session.window {
            "the open window"
        } else {
            "in-process (this MCP server)"
        };
        text(format!(
            "Rxcircuit sessions:\n- {}: {what}, pid {}, reachable; {summary}",
            session_id(),
            std::process::id()
        ))
    }

    fn status(&mut self) -> ToolResult {
        let summary = self.page_summary();
        let (u, r) = self
            .session
            .with_engine(|e, _| e.history_len())
            .unwrap_or((0, 0));
        text(format!(
            "connected to {} ({} Rxcircuit {}): {summary}; {u} undo step(s), {r} redo step(s)",
            session_id(),
            if self.session.window {
                "the open window of"
            } else {
                "in-process"
            },
            rxc_model::PROG_VERSION
        ))
    }

    fn eval_tcl(&mut self, a: &Args) -> ToolResult {
        let script = a.str("script")?;
        reply(self.session.eval(script), None)
    }

    fn open_file(&mut self, a: &Args) -> ToolResult {
        let path = a.str("path")?;
        // `page load` reports a missing file only as a message (as XCircuit does); a
        // tool call should fail. The lookup is the loader's (suffix .ps, library dirs).
        let found = Path::new(path).is_file()
            || self
                .session
                .with_engine(|e, _| e.env.find(path, ".ps").is_some())
                .unwrap_or(false);
        if !found {
            return Err(format!("Can't find file {path}"));
        }
        let mut ev = self.session.call(&["xcircuit::page", "load", path]);
        // `page load` only prints why a file could not be read
        if ev.output.contains("Error:") && !ev.output.contains("Loaded file") {
            ev.ok = false;
            ev.result = format!("Could not load {path}");
        }
        reply(ev, Some(format!("loaded {path}")))
    }

    fn save_file(&mut self, a: &Args) -> ToolResult {
        match a.opt_str("path")?.filter(|p| !p.is_empty()) {
            Some(p) => {
                let ev = self.session.call(&["xcircuit::page", "save", p]);
                reply(ev, Some(format!("saved to {p}")))
            }
            None => {
                let ev = self.session.call(&["xcircuit::page", "save"]);
                reply(ev, Some("saved".into()))
            }
        }
    }

    fn export_svg(&mut self, a: &Args) -> ToolResult {
        let path = a.opt_str("path")?.filter(|p| !p.is_empty());
        let bytes = self
            .session
            .with_engine(|e, ev| e.svg_bytes(false, ev))
            .ok_or(BUSY)?;
        let mut head = String::new();
        if let Some(p) = path {
            let file = svg_name(p);
            std::fs::write(&file, &bytes).map_err(|e| format!("cannot write {file}: {e}"))?;
            if bytes.len() > MAX_RETURN_BYTES {
                return text(format!(
                    "SVG written to {file} ({} bytes; too large to return inline)",
                    bytes.len()
                ));
            }
            head = format!("SVG written to {file}\n");
        } else if bytes.len() > MAX_RETURN_BYTES {
            return Err(format!(
                "the SVG is {} bytes, too large to return inline; give a path to write it to a file",
                bytes.len()
            ));
        }
        text(head + &String::from_utf8_lossy(&bytes))
    }

    fn write_netlist(&mut self, a: &Args) -> ToolResult {
        let fi = a
            .opt_enum("format", &NETLIST_FORMATS)?
            .ok_or("'format' must be a non-empty string")?;
        let fmt = NETLIST_FORMATS.get(fi).copied().unwrap_or("spice");
        let path = a.opt_str("path")?.filter(|p| !p.is_empty());
        let mut msgs = String::new();
        let r = self
            .session
            .with_engine(|e, ev| {
                e.prints.clear();
                let r = e.atomic("Write Netlist", rxc_engine::Undo::Skip, |e| {
                    e.netlist(fmt, fmt, ev)
                });
                for p in e.prints.drain(..) {
                    if let rxc_engine::Print::Status(s) | rxc_engine::Print::Console(s) = p {
                        msgs.push_str(s.trim_end_matches('\n'));
                        msgs.push('\n');
                    }
                }
                r
            })
            .ok_or(BUSY)?;
        let (name, bytes) = r.map_err(|e| with_output(&e, &msgs))?;
        let file = path.map(str::to_string).unwrap_or(name);
        std::fs::write(&file, &bytes)
            .map_err(|e| format!("Could not open file {file} for writing: {e}"))?;
        let mut out = with_output(
            &format!("{fmt} netlist written to {file} ({} bytes)", bytes.len()),
            &msgs,
        );
        if bytes.len() <= MAX_RETURN_BYTES {
            out.push_str("\n--- netlist ---\n");
            out.push_str(&String::from_utf8_lossy(&bytes));
        }
        text(out)
    }

    fn search(&mut self, a: &Args) -> ToolResult {
        let query = a.str("query")?;
        let kind = a.opt_enum("kind", &KINDS)?;
        let limit = a.opt_int("limit", i64::MIN, i64::MAX)?.unwrap_or(20);
        let found = self.catalog()?.search(query, kind, limit)?;
        if found.is_empty() {
            return text(format!(
                "nothing in the catalog matches '{query}'; try other words or list_live"
            ));
        }
        let lines: Vec<String> = found.iter().map(|e| summary_line(e)).collect();
        text(format!(
            "{} result(s) for '{query}':\n{}",
            found.len(),
            lines.join("\n")
        ))
    }

    fn describe(&mut self, a: &Args) -> ToolResult {
        let name = a.str("name")?;
        let kind = a.opt_enum("kind", &KINDS)?;
        let cat = self.catalog()?;
        if let Some(e) = cat.find(name, kind) {
            return text(e.json.to_pretty());
        }
        let near: Vec<String> = cat
            .search(name, kind, 5)
            .map(|v| v.iter().map(|e| e.name.clone()).collect())
            .unwrap_or_default();
        let hint = if near.is_empty() {
            String::new()
        } else {
            format!("; did you mean: {}", near.join(", "))
        };
        Err(format!("no catalog entry named '{name}'{hint}"))
    }

    fn run_function(&mut self, a: &Args) -> ToolResult {
        let name = a.str("name")?;
        let value = a.opt_int("value", -32768, 32767)?;
        if keys::string_to_func(name, None) < 0 {
            let near = self
                .catalog()
                .ok()
                .and_then(|c| c.search(name, Some(1), 5).ok())
                .map(|v| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>())
                .unwrap_or_default();
            let hint = if near.is_empty() {
                String::new()
            } else {
                format!("; did you mean: {}", near.join(", "))
            };
            return Err(format!("'{name}' is not a known function{hint}"));
        }
        let before = state(&self.session);
        let v = value.map(|v| v.to_string());
        let mut words = vec!["xcircuit::action", name];
        if let Some(v) = &v {
            words.push(v);
        }
        let ev = self.session.call(&words);
        let after = state(&self.session);
        let mut note = String::new();
        if let Some(e) = self
            .catalog()
            .ok()
            .and_then(|c| c.find(name, Some(1)))
            .and_then(|e| e.field("context"))
        {
            note = format!(" (works {e})");
        }
        if before == after {
            note.push_str(
                " (no change: the function may need a selection, the pointer or a window)",
            );
        }
        let done = format!(
            "ran function {name}{}{note}",
            v.as_deref().map(|v| format!(" {v}")).unwrap_or_default()
        );
        reply(ev, Some(done))
    }

    fn run_menu(&mut self, a: &Args) -> ToolResult {
        let raw = a.str("path")?;
        let path = menu_path(raw);
        let allow_dialog = a.opt_bool("allow_dialog")?.unwrap_or(false);
        let cat = self.catalog()?;
        let path = renamed(&path);
        if path == "File > Export > Export PDF" {
            return Err(format!(
                "{path} asks for a file name: use the export_pdf tool."
            ));
        }
        if let Some(&(name, script)) = WINDOW_ENTRIES.iter().find(|(n, _)| *n == path) {
            let Some(script) = script else {
                return Err(format!(
                    "{name} needs a window, and an MCP session has none (see the CLI: rxcircuit gui)."
                ));
            };
            let ev = self.session.eval(script);
            return reply(ev, Some(format!("invoked {name}")));
        }
        let Some(e) = cat.find(&path, Some(2)) else {
            return Err(format!("no menu entry \"{path}\" (see list_live menus)"));
        };
        let path = e.name.clone();
        let tcl = e.field("tcl").unwrap_or("").to_string();
        if let Some(r) = e.field("remote").filter(|r| !r.is_empty()) {
            return Err(format!("{path}: {r}"));
        }
        if menu_refused(&tcl) {
            return Err(format!(
                "{path} would close Rxcircuit or a window: refused for remote clients"
            ));
        }
        let dialog = e.flag("opens_dialog") || DIALOG_TOOLBAR.iter().any(|(p, _)| *p == path);
        if dialog && !allow_dialog {
            return Err(format!(
                "{path} opens a dialog that waits for the user (it runs: {tcl}). Use eval_tcl with the underlying commands instead, or call run_menu with allow_dialog=true to open the dialog for the user."
            ));
        }
        if dialog {
            return Err(format!(
                "{path} opens a dialog, and Rxcircuit has no window yet: nobody could answer it. Use eval_tcl with the underlying commands instead (search_functions / describe_function show them)."
            ));
        }
        match menu_action(&path, &tcl) {
            MenuAction::Script(s) => {
                let ev = self.session.eval(&s);
                if ev.ok {
                    reply(ev, Some(format!("invoked {path}")))
                } else {
                    // on a library page `netlist` fails without a message (as XCircuit does)
                    let why = if ev.result.is_empty() && path.starts_with("Netlist > ") {
                        "there is no netlist for a library page: show a drawing page first (eval_tcl: xcircuit::page goto 1)"
                    } else {
                        &ev.result
                    };
                    Err(with_output(&format!("{path}: {why}"), &ev.output))
                }
            }
            MenuAction::NeedsWindow(hint) => Err(format!(
                "{path} needs a window (it starts an interactive mode or uses Tk), and Rxcircuit has none yet. {hint}"
            )),
        }
    }

    fn list_live(&mut self, a: &Args) -> ToolResult {
        let wi = a
            .opt_enum("what", &LIVE_KINDS)?
            .ok_or("'what' must be commands, functions or menus")?;
        let lines: Vec<String> = match wi {
            0 => {
                let ev = self
                    .session
                    .eval("join [lsort [info commands ::xcircuit::*]] \\n");
                if !ev.ok {
                    return Err(ev.result);
                }
                ev.result.lines().map(str::to_string).collect()
            }
            1 => {
                let ev = self.session.eval(
                    "set _o {}\n\
                     foreach _f [lsort -dictionary [xcircuit::bindkey]] {\n\
                      if {$_f eq {}} continue\n\
                      set _k {}; catch {set _k [xcircuit::bindkey -func $_f]}\n\
                      append _o \"$_f: $_k\\n\"}\n\
                     unset -nocomplain _f _k\n\
                     set _o",
                );
                let _ = self.session.eval("unset -nocomplain _o");
                if !ev.ok {
                    return Err(ev.result);
                }
                ev.result.lines().map(str::to_string).collect()
            }
            _ => {
                let cat = self.catalog()?;
                cat.kind("menus")
                    .iter()
                    .map(|e| {
                        let tcl = e.field("tcl").unwrap_or("");
                        let note = if e.field("remote").is_some() || menu_refused(tcl) {
                            " (refused)"
                        } else if e.flag("opens_dialog")
                            || DIALOG_TOOLBAR.iter().any(|(p, _)| *p == e.name)
                        {
                            " (opens a dialog)"
                        } else if self.session.window {
                            ""
                        } else if matches!(menu_action(&e.name, tcl), MenuAction::NeedsWindow(_)) {
                            " (needs a window)"
                        } else {
                            ""
                        };
                        format!("{}{note}", e.name)
                    })
                    .chain(WINDOW_ENTRIES.iter().map(|(n, script)| match script {
                        Some(_) => n.to_string(),
                        None if self.session.window => n.to_string(),
                        None => format!("{n} (needs a window)"),
                    }))
                    .collect()
            }
        };
        let lines: Vec<&String> = lines.iter().filter(|l| !l.trim().is_empty()).collect();
        let what = LIVE_KINDS.get(wi).copied().unwrap_or("");
        text(format!(
            "{} {what} in Rxcircuit:\n{}",
            lines.len(),
            lines
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }

    fn undo_redo(&mut self, undo: bool) -> ToolResult {
        let before = state(&self.session).map(|s| s.1);
        let ev = self.session.call(&[if undo {
            "xcircuit::undo"
        } else {
            "xcircuit::redo"
        }]);
        let after = state(&self.session).map(|s| s.1);
        let done = if before == after {
            if undo {
                "nothing to undo"
            } else {
                "nothing to redo"
            }
        } else if undo {
            "undone"
        } else {
            "redone"
        };
        reply(ev, Some(done.into()))
    }

    fn render(&mut self, a: &Args) -> ToolResult {
        let page = a.opt_int("page", 1, 255)?;
        let width = a.opt_int("width", 1, MAX_RENDER_DIM)?;
        let height = a.opt_int("height", 1, MAX_RENDER_DIM)?;
        let dpi = a.opt_num("dpi", DPI_RANGE.0, DPI_RANGE.1)?.unwrap_or(100.0);
        let pages = page_numbers(&mut self.session);
        let r = self
            .session
            .with_engine(|e, ev| -> Result<(usize, u32, u32, Vec<u8>), String> {
                let p = match page {
                    Some(p) => {
                        let i = (p - 1) as usize;
                        if !e.page_list().contains(&i) {
                            return Err(format!(
                                "no page {p} (pages in use: {})",
                                page_list_text(&pages)
                            ));
                        }
                        i
                    }
                    None => e.doc.page,
                };
                rxc_text::bbox::calcbbox_page(&mut e.doc, p, ev);
                let size = match (width, height) {
                    (None, None) => None,
                    (w, h) => {
                        let (dw, dh) =
                            rxc_render::raster::default_size(&e.doc, p, dpi).unwrap_or((1, 1));
                        let (dw, dh) = (dw.max(1) as f64, dh.max(1) as f64);
                        let (w, h) = match (w, h) {
                            (Some(w), Some(h)) => (w as f64, h as f64),
                            (Some(w), None) => (w as f64, w as f64 * dh / dw),
                            (None, Some(h)) => (h as f64 * dw / dh, h as f64),
                            (None, None) => (dw, dh),
                        };
                        let lim = MAX_RENDER_DIM as f64;
                        Some((
                            w.round().clamp(1.0, lim) as u32,
                            h.round().clamp(1.0, lim) as u32,
                        ))
                    }
                };
                let size = size.or_else(|| {
                    // default size, limited to MAX_RENDER_DIM keeping the aspect ratio
                    let (w, h) = rxc_render::raster::default_size(&e.doc, p, dpi)?;
                    let m = w.max(h).max(1) as f64;
                    let lim = MAX_RENDER_DIM as f64;
                    (m > lim).then(|| {
                        let f = lim / m;
                        (
                            ((w as f64 * f).round() as u32).max(1),
                            ((h as f64 * f).round() as u32).max(1),
                        )
                    })
                });
                let opts = rxc_render::RenderOptions { dpi, size };
                let img = e
                    .atomic("Render", rxc_engine::Undo::Skip, |e| {
                        Ok(rxc_render::render_page_rgba(&mut e.doc, ev, p, &opts))
                    })
                    .map_err(|m| format!("render failed: {m}"))?;
                Ok((p, img.width, img.height, rxc_render::encode_png(&img)))
            })
            .ok_or(BUSY)??;
        let (p, w, h, png) = r;
        Ok(vec![
            Content::Text(format!("page {} rendered at {w}x{h} pixels", p + 1)),
            Content::Image {
                data: base64::encode(&png),
                mime: "image/png",
            },
        ])
    }

    fn export_pdf(&mut self, a: &Args) -> ToolResult {
        let path = a.str("path")?;
        let all = a.opt_bool("all")?.unwrap_or(false);
        let used = page_numbers(&mut self.session);
        let mut pages: Vec<usize> = Vec::new();
        if let Some(v) = a.get("pages") {
            let Some(list) = v.as_array() else {
                return Err("'pages' must be an array of page numbers".into());
            };
            if list.len() > 255 {
                return Err("'pages' has too many entries".into());
            }
            for x in list {
                match x.as_i64() {
                    Some(p) if p >= 1 && used.contains(&(p as usize)) => pages.push(p as usize - 1),
                    _ => {
                        return Err(format!(
                            "no page {} (pages in use: {})",
                            x.to_json(),
                            page_list_text(&used)
                        ))
                    }
                }
            }
        }
        let (pdf, list) = self
            .session
            .with_engine(|e, ev| {
                if pages.is_empty() {
                    pages = if all { e.page_list() } else { vec![e.doc.page] };
                }
                for &p in &pages {
                    rxc_text::bbox::calcbbox_page(&mut e.doc, p, ev);
                }
                let pdf = e
                    .atomic("Export PDF", rxc_engine::Undo::Skip, |e| {
                        Ok(rxc_render::pdf_export(&mut e.doc, ev, &pages))
                    })
                    .unwrap_or_default();
                (pdf, pages.iter().map(|p| p + 1).collect::<Vec<_>>())
            })
            .ok_or(BUSY)?;
        if Path::new(path).is_dir() {
            return Err(format!("{path} is a directory"));
        }
        std::fs::write(path, &pdf).map_err(|e| format!("cannot write {path}: {e}"))?;
        text(format!(
            "PDF written to {path} ({} bytes; page(s) {})",
            pdf.len(),
            page_list_text(&list)
        ))
    }
}

// ------------------------------------------------------------------ menus

/// Menu scripts that would close XCircuit or a window (`_REFUSED_MENU` of xc_mcp and the
/// live check in its `run_menu`).
fn menu_refused(tcl: &str) -> bool {
    let l = tcl.to_lowercase();
    if l.contains("closewindow") || l.contains("quitnocheck") {
        return true;
    }
    // \bquit\b
    let b = l.as_bytes();
    let word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
    let mut from = 0;
    while let Some(i) = l.get(from..).and_then(|s| s.find("quit")) {
        let at = from + i;
        let before = if at == 0 { None } else { b.get(at - 1) };
        if !word(before) && !word(b.get(at + 4)) {
            return true;
        }
        from = at + 4;
    }
    false
}

/// Toolbar-button menu entries that open a dialog when something is selected.
const DIALOG_TOOLBAR: [(&str, &str); 2] = [
    ("Edit > Make User Object", "xcircuit::promptmakeobject"),
    (
        "Edit > Rotate/Flip > Rescale",
        "xcircuit::promptelementsize",
    ),
];

enum MenuAction {
    Script(String),
    /// Needs the pointer or Tk; the text says what to use instead.
    NeedsWindow(&'static str),
}

/// Menu names of the Rxcircuit window that are not the catalog's: (window, catalog).
const RENAMED: [(&str, &str); 8] = [
    (
        "Netlist > Component Numbers > Auto-number Components",
        "Netlist > Auto-number Components",
    ),
    (
        "Netlist > Component Numbers > Un-number Components",
        "Netlist > Un-number Components",
    ),
    ("About > Help", "Options > Help"),
    ("Options > Help!", "Options > Help"),
    ("Options > Show Toolbar", "Options > Disable Toolbar"),
    ("Options > Show/Hide Toolbar", "Options > Disable Toolbar"),
    ("File > Terminal > Tcl Console", "File > Tcl Console"),
    (
        "Options > Grid > Units > Drawing Scale",
        "Options > Grid > Grid type/display > Drawing Scale",
    ),
];

/// Entries of the Rxcircuit window that the catalog does not list, with the script each
/// runs; `None` for those that only act on a window.
const WINDOW_ENTRIES: [(&str, Option<&str>); 31] = [
    (
        "Netlist > Component Numbers > Renumber Components...",
        Some("renumber"),
    ),
    (
        "Netlist > Component Numbers > Check Component Numbers",
        Some("checknumbers"),
    ),
    (
        "Options > Grid > Grid On/Off",
        Some("if {[xcircuit::config grid]} {xcircuit::config grid off} else {xcircuit::config grid on}"),
    ),
    (
        "Options > Grid > Axes On/Off",
        Some("if {[xcircuit::config axis]} {xcircuit::config axis off} else {xcircuit::config axis on}"),
    ),
    (
        "Options > Snap-to > Snap On/Off",
        Some("if {[xcircuit::config snap]} {xcircuit::config snap off} else {xcircuit::config snap on}"),
    ),
    (
        "Options > Grid > Double Snap",
        Some("xcircuit::config snap spacing [expr {2 * [xcircuit::config snap space]}]"),
    ),
    (
        "Options > Grid > Halve Snap",
        Some("xcircuit::config snap spacing [expr {[xcircuit::config snap space] / 2.0}]"),
    ),
    (
        "Options > Grid > Units > Decimal Inches",
        Some("xcircuit::config coordstyle {decimal inches}"),
    ),
    (
        "Options > Grid > Units > Fractional Inches",
        Some("xcircuit::config coordstyle {fractional inches}"),
    ),
    (
        "Options > Grid > Units > Centimeters",
        Some("xcircuit::config coordstyle centimeters"),
    ),
    (
        "Options > Grid > Units > Internal Units",
        Some("xcircuit::config coordstyle {internal units}"),
    ),
    ("Options > Grid > Grid Type > Line", None),
    ("Options > Grid > Grid Type > Dot", None),
    ("Options > Undo Steps...", None),
    ("Options > Key Bindings...", None),
    ("File > Terminal > Shell", None),
    ("File > Load PDK Symbols...", Some("loadpdk")),
    (
        "Netlist > Unhighlight Connectivity",
        Some("xcircuit::netlist unhighlight"),
    ),
    ("Simulate > Run Drawing", Some("simulate")),
    ("Simulate > Run Test Circuit...", None),
    ("Simulate > Stop", None),
    ("Simulate > Open Waveforms", Some("waves")),
    ("Simulate > Simulator Settings...", None),
    ("About > About Rxcircuit", None),
    ("About > Command Catalog...", None),
    (
        "About > Tutorials > Inverter",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials inverter.tcl]"),
    ),
    (
        "About > Tutorials > NAND Gate",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials nand2.tcl]"),
    ),
    (
        "About > Tutorials > NOR Gate",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials nor2.tcl]"),
    ),
    (
        "About > Tutorials > Transmission Gate",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials tgate.tcl]"),
    ),
    (
        "About > Tutorials > 2-to-1 Multiplexer",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials mux2.tcl]"),
    ),
    (
        "About > Tutorials > 5-Transistor Amplifier",
        Some("source [file join $::XCIRCUIT_LIB_DIR tutorials amp5t.tcl]"),
    ),
];

const NEED_SELECTION: &str =
    "if {[select] == 0} {error {nothing is selected: select elements first (eval_tcl: select <handles>, or select get); without a window the interactive mode is not available}}";

/// What a menu entry runs here. Entries that press a toolbar button run the button's
/// command for a selection (`createtoolbar` in wrapper.tcl); without a selection the
/// button starts a pointer mode, which needs a window.
fn menu_action(path: &str, tcl: &str) -> MenuAction {
    let sel = |cmd: &str| MenuAction::Script(format!("{NEED_SELECTION}\n{cmd}"));
    if let Some(rest) = path.strip_prefix("Edit > Rotate/Flip > Rotate ") {
        let (ccw, deg) = match rest.strip_prefix("CCW ") {
            Some(d) => (true, d),
            None => (false, rest.strip_prefix("CW ").unwrap_or("")),
        };
        if let Ok(d) = deg.trim().parse::<i32>() {
            let d = if ccw { -d } else { d };
            return sel(&format!("rotate {d}"));
        }
    }
    match path {
        "Edit > Delete" => return sel("delete selected"),
        "Edit > Rotate/Flip > Flip Horizontal" => return sel("flip horizontal"),
        "Edit > Rotate/Flip > Flip Vertical" => return sel("flip vertical"),
        "Edit > Join" => return sel("path join selected"),
        "Edit > Unjoin" => return sel("path unjoin selected"),
        "Edit > Push Selected" => return sel("push selected"),
        "Edit > Move" => {
            return MenuAction::NeedsWindow("Use eval_tcl: move selected {dx dy}.");
        }
        "Edit > Copy" => {
            return MenuAction::NeedsWindow("Use eval_tcl: copy selected {dx dy}.");
        }
        "Edit > Edit" => {
            return MenuAction::NeedsWindow(
                "Use eval_tcl with label, polygon, arc, ... on the element's handle.",
            );
        }
        "Edit > Make Arc" | "Edit > Make Box" | "Edit > Make Spline" | "Edit > Make Wire" => {
            return MenuAction::NeedsWindow(
                "Use eval_tcl: arc make {x y} r, polygon make box {x1 y1} {x2 y2}, spline make ..., polygon make N {x y} ...",
            );
        }
        "Text > Make Text"
        | "Netlist > Make Pin"
        | "Netlist > Make Info Pin"
        | "Netlist > Make Global Pin" => {
            return MenuAction::NeedsWindow(
                "Use eval_tcl: label make normal|pin|global|info {text} {x y}.",
            );
        }
        "Window > Pan" => return MenuAction::NeedsWindow("Use eval_tcl: pan ..."),
        "Text > Parameterize" => {
            return MenuAction::NeedsWindow(
                "Use eval_tcl: xcircuit::parameter make substring <name>.",
            );
        }
        "Text > Modify Text..." => {
            return MenuAction::NeedsWindow("Use eval_tcl: xcircuit::label text <text>.");
        }
        "Options > Elements > Color > Add New Color" => {
            return MenuAction::NeedsWindow("Use eval_tcl: xcircuit::color add <#rrggbb>.");
        }
        "File > New Window"
        | "File > Rxcircuit MCP Server"
        | "File > XCircuit MCP"
        | "Options > Disable Toolbar" => {
            return MenuAction::NeedsWindow("");
        }
        _ => {}
    }
    if tcl.contains("${window}") || tcl.contains("$XCOps(focus)") || tcl.contains("tk_popup") {
        return MenuAction::NeedsWindow("");
    }
    MenuAction::Script(tcl.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_patterns() {
        assert!(menu_refused("quit"));
        assert!(menu_refused("xcircuit::quit"));
        assert!(menu_refused("xcircuit::closewindow ${window}"));
        assert!(!menu_refused("xcircuit::quitting_time"));
        assert!(!menu_refused("zoom view; refresh"));
    }

    #[test]
    fn svg_names() {
        assert_eq!(svg_name("/a/b.ps"), "/a/b.svg");
        assert_eq!(svg_name("/a.d/b"), "/a.d/b.svg");
        assert_eq!(svg_name("x.svg"), "x.svg");
    }
}
