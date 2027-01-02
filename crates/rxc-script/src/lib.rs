// SPDX-License-Identifier: MIT
//! rxc-script (L5): XCircuit's Tcl scripting on `rxc-tcl`.
//!
//! [`Script`] is a Tcl interpreter with the 51 `xcircuit::` commands bound to an
//! [`Engine`], with the C argument syntax, results and error messages (see
//! `docs/tcl-compat.md`). The commands are also imported into the global namespace, as
//! `xcircuit.tcl` does. Command tags (`xcircuit::tag`) run after each command like
//! `XcTagCallback`.
//!
//! [`Evaluator`] is a standalone interpreter for expression parameters (used by the CLI
//! when no engine is involved).
//!
//! Re-entrancy: expression parameters are evaluated by the same interpreter while an
//! `xcircuit::` command runs. A nested `xcircuit::` call then finds the engine busy and
//! answers as the C program does when no document state is involved (`netlist` gives
//! "No netlist.", `color index N` gives N) or fails with an error; it never panics.

pub mod args;
mod cmds_doc;
mod cmds_elem;
mod cmds_misc;
pub mod pdk;
pub mod probes;
pub use cmds_doc::NUMBER_COMMANDS;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
#[cfg(not(target_arch = "wasm32"))]
pub mod sim;

/// A grid or snap spacing in the page's units (`measurestr`).
pub fn measure(v: f32, page: &rxc_model::Page) -> String {
    cmds_doc::measure_str(v, page).trim().to_string()
}

use rxc_engine::{Engine, Print};
use rxc_model::params::{ExprEval, TCL_ERROR, TCL_OK, TCL_RETURN};
use rxc_tcl::{Interp, TclError};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Result of a command handler: `Ok`/`Err` with an explicit result, or `None` for "the
/// result the interpreter has" (set by the status printing of the C program).
pub(crate) type Res = Result<Option<String>, Option<String>>;

pub(crate) fn ok(s: impl Into<String>) -> Res {
    Ok(Some(s.into()))
}
pub(crate) fn err(s: impl Into<String>) -> Res {
    Err(Some(s.into()))
}

/// Handler context: the engine, the interpreter (for expression parameters) and the
/// tag callbacks to run after the command.
pub(crate) struct Cx<'a> {
    pub e: &'a mut Engine,
    pub it: &'a mut Interp,
    pub tags: Vec<Vec<String>>,
    pub table: &'a TagTable,
}

impl Cx<'_> {
    /// `return XcTagCallback(interp, objc, objv)` with the current result.
    pub fn done(&mut self, objv: &[String], r: Option<String>) -> Res {
        self.tags.push(objv.to_vec());
        Ok(r)
    }
}

/// Run `$body` with the engine and an evaluator on the interpreter.
macro_rules! with_ev {
    ($cx:expr, |$e:ident, $ev:ident| $body:expr) => {{
        let mut __ev = $crate::InterpEval(&mut *$cx.it);
        let $e = &mut *$cx.e;
        let $ev: &mut dyn rxc_model::params::ExprEval = &mut __ev;
        $body
    }};
}
pub(crate) use with_ev;

/// `ExprEval` on an existing interpreter (`evaluate_raw`).
pub struct InterpEval<'a>(pub &'a mut Interp);

fn eval_result(r: Result<String, TclError>) -> (i32, String) {
    match r {
        Ok(r) => (TCL_OK, r),
        Err(TclError::Error { msg, .. }) => (TCL_ERROR, msg),
        Err(TclError::Return { value, .. }) => (TCL_RETURN, value),
        Err(TclError::Break) => (3, String::new()),
        Err(TclError::Continue) => (4, String::new()),
        Err(TclError::Other { code, value }) => (code, value),
        Err(TclError::Exit(_)) => (TCL_ERROR, "exit is not allowed here".into()),
    }
}

impl ExprEval for InterpEval<'_> {
    fn eval(&mut self, script: &str) -> (i32, String) {
        eval_result(self.0.eval_global(script))
    }
}

pub(crate) type Handler = fn(&mut Cx, &[String]) -> Res;

/// The `xcircuit::` commands (`xc_commands` in xcwrap.c).
pub const COMMANDS: [&str; 54] = [
    "action",
    "standardaction",
    "start",
    "tag",
    "refresh",
    "library",
    "technology",
    "loadfont",
    "cursor",
    "bindkey",
    "filerecover",
    "color",
    "fill",
    "border",
    "quit",
    "quitnocheck",
    "promptsavepage",
    "eventmode",
    "delete",
    "undo",
    "redo",
    "select",
    "deselect",
    "copy",
    "move",
    "edit",
    "parameter",
    "push",
    "pop",
    "rotate",
    "flip",
    "config",
    "page",
    "zoom",
    "pan",
    "element",
    "label",
    "polygon",
    "instance",
    "spline",
    "path",
    "arc",
    "graphic",
    "object",
    "here",
    "netlist",
    "symbol",
    "schematic",
    "spice",
    "svg",
    "simple",
    "renumber",
    "checknumbers",
    "loadpdk",
];

fn handler(name: &str) -> Option<Handler> {
    cmds_elem::handler(name)
        .or_else(|| cmds_doc::handler(name))
        .or_else(|| cmds_misc::handler(name))
        .or_else(|| (name == "loadpdk").then_some(pdk::loadpdk as Handler))
}

/// The result left by the C status printing (`catch {xcircuit::print ...}` gives "1",
/// `puts` gives "").
fn residual(prints: &[Print], log_grew: bool) -> String {
    match prints.last() {
        Some(Print::Window(_)) => "1".into(),
        Some(Print::Status(s)) if s.is_empty() => "1".into(),
        Some(_) => String::new(),
        None => {
            let _ = log_grew;
            String::new()
        }
    }
}

/// Command tags (`XcTagTable`).
pub type TagTable = Rc<RefCell<HashMap<String, String>>>;

/// `XcTagCallback`: run the tag of `objv[0]` (if any) with Tk-style % substitutions.
/// Returns the new result.
pub(crate) fn tag_callback(
    it: &mut Interp,
    tags: &TagTable,
    objv: &[String],
    result: String,
) -> Result<String, TclError> {
    let mut root = objv.first().map(String::as_str).unwrap_or("");
    root = root.strip_prefix("::").unwrap_or(root);
    root = root.strip_prefix("xcircuit::").unwrap_or(root);
    let Some(post) = tags.borrow().get(root).cloned() else {
        return Ok(result);
    };
    let mut out = String::new();
    let mut reset = false;
    let mut chars = post.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek().copied() {
            Some('W') => {
                chars.next();
            }
            Some('R') | Some('r') => {
                if chars.next() == Some('R') {
                    reset = true;
                }
                out.push('"');
                out.push_str(&result);
                out.push('"');
            }
            Some('#') => {
                chars.next();
                out.push_str(&objv.len().to_string());
            }
            Some(d @ '0'..='5') => {
                chars.next();
                let i = (d as u8 - b'0') as usize;
                if let Some(a) = objv.get(i) {
                    out.push_str(a);
                }
            }
            Some('N') => {
                chars.next();
                out.push('{');
                out.push_str(&objv.get(1..).map(|a| a.join(" ")).unwrap_or_default());
                out.push('}');
            }
            Some('%') => {
                chars.next();
                out.push('%');
            }
            _ => out.push('%'),
        }
    }
    let r = it.eval(&out)?;
    Ok(if reset { r } else { result })
}

/// Answers for nested calls while the engine is busy evaluating parameters.
fn busy_answer(name: &str, args: &[String]) -> Result<String, TclError> {
    match name {
        "netlist" => {
            if args.len() < 2 {
                Err(TclError::msg(args::wrong_args(args, 1, "option ?arg ...?")))
            } else {
                Err(TclError::msg("No netlist."))
            }
        }
        "color" => match (args.get(1).map(String::as_str), args.get(2)) {
            (Some("index"), Some(c)) => {
                if c == "inherit" {
                    Ok("-1".into())
                } else if let Ok(v) = args::get_int(c) {
                    Ok(v.to_string())
                } else {
                    Err(TclError::msg(format!("Unknown color name {c}")))
                }
            }
            _ => Err(TclError::msg("xcircuit: engine busy")),
        },
        _ => Err(TclError::msg("xcircuit: engine busy")),
    }
}

fn dispatch(
    eng: &Rc<RefCell<Engine>>,
    tags: &TagTable,
    it: &mut Interp,
    args: &[String],
    name: &str,
    h: Handler,
) -> Result<String, TclError> {
    let (res, internal, final_tags) = {
        let Ok(mut e) = eng.try_borrow_mut() else {
            return busy_answer(name, args);
        };
        e.prints.clear();
        e.tag_calls.clear();
        let log0 = e.doc.log.len();
        let mut cx = Cx {
            e: &mut e,
            it,
            tags: Vec::new(),
            table: tags,
        };
        // Every command that changes the document is one undo step (unless it records
        // its own); `undo`/`redo` themselves are not. XCircuit records no undo step for
        // several Tcl commands (element creation, move, copy); Rxcircuit records all.
        let point = (!matches!(name, "undo" | "redo")).then(|| cx.e.begin_command(name));
        let r = h(&mut cx, args);
        if let Some(p) = point {
            cx.e.end_command(p);
        }
        let ftags = std::mem::take(&mut cx.tags);
        let grew = e.doc.log.len() > log0;
        let resid = residual(&e.prints, grew);
        let internal = std::mem::take(&mut e.tag_calls);
        let res = match r {
            Ok(v) => Ok(v.unwrap_or(resid)),
            Err(v) => Err(v.unwrap_or(resid)),
        };
        (res, internal, ftags)
    };
    for t in internal {
        // XcInternalTagCall: the result is kept unless the tag resets it
        tag_callback(it, tags, &t, String::new())?;
    }
    if matches!(name, "quit" | "quitnocheck") && res.is_ok() {
        return Err(TclError::Exit(0));
    }
    match res {
        Ok(mut r) => {
            for t in final_tags {
                r = tag_callback(it, tags, &t, r)?;
            }
            Ok(r)
        }
        Err(m) => Err(TclError::msg(m)),
    }
}

/// A Tcl interpreter with the `xcircuit::` commands bound to an engine.
pub struct Script {
    pub interp: Interp,
    pub engine: Rc<RefCell<Engine>>,
    pub tags: TagTable,
    /// The simulations (`simulate`, `waves`, ...).
    #[cfg(not(target_arch = "wasm32"))]
    pub sim: Rc<sim::Sim>,
}

impl Script {
    /// Register the commands on a new interpreter and import them into the global
    /// namespace (as `xcircuit.tcl` does with `pushnamespace xcircuit`).
    pub fn new(engine: Engine) -> Script {
        let mut interp = Interp::new();
        let engine = Rc::new(RefCell::new(engine));
        let tags: TagTable = Rc::new(RefCell::new(HashMap::new()));
        for name in COMMANDS {
            let Some(h) = handler(name) else { continue };
            let eng = engine.clone();
            let tg = tags.clone();
            let f: rxc_tcl::CmdFn =
                Rc::new(move |it: &mut Interp, a: &[String]| dispatch(&eng, &tg, it, a, name, h));
            if name == "simple" {
                interp.register("simple", f);
            } else {
                interp.register(&format!("xcircuit::{name}"), f);
            }
        }
        let _ = interp.eval("namespace eval xcircuit namespace export *");
        for name in COMMANDS {
            if name == "simple" {
                continue;
            }
            if !interp.has_command(name) {
                let _ = interp.eval(&format!("namespace import ::xcircuit::{name}"));
            }
        }
        if let Ok(e) = engine.try_borrow() {
            let _ = interp.set_var("XCIRCUIT_VERSION", rxc_model::PROG_VERSION);
            let _ = interp.set_var("XCIRCUIT_REVISION", rxc_model::PROG_REVISION);
            if let Some(d) = e.env.lib_dirs.first() {
                let d = d.to_string_lossy().to_string();
                let _ = interp.set_var("XCIRCUIT_LIB_DIR", &d);
                let _ = interp.set_var("XCIRCUIT_SRC_DIR", &d);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let sim = {
            let sim = Rc::new(sim::Sim::default());
            *sim.rc.borrow_mut() = sim::home().map(|h| h.join(sim::RC_FILE));
            sim::install(&mut interp, &sim, &engine);
            sim
        };
        Script {
            interp,
            engine,
            tags,
            #[cfg(not(target_arch = "wasm32"))]
            sim,
        }
    }

    /// Evaluate a script at the global level.
    pub fn eval(&mut self, script: &str) -> Result<String, TclError> {
        self.interp.eval_global(script)
    }
}

/// Tcl interpreter for expression parameters, without an engine.
pub struct Evaluator {
    pub interp: Interp,
}

impl Default for Evaluator {
    fn default() -> Self {
        Evaluator::new()
    }
}

impl Evaluator {
    pub fn new() -> Evaluator {
        let mut interp = Interp::new();
        // Debug builds use ~25 KB of native stack per Tcl proc level; expression
        // parameters are shallow, so the default budget is enough.
        for name in ["netlist", "color"] {
            let f: rxc_tcl::CmdFn =
                Rc::new(move |_i: &mut Interp, a: &[String]| busy_answer(name, a));
            interp.register(&format!("xcircuit::{name}"), f.clone());
            interp.register(name, f);
        }
        Evaluator { interp }
    }
}

impl ExprEval for Evaluator {
    fn eval(&mut self, script: &str) -> (i32, String) {
        // Tcl_SaveInterpState / Tcl_RestoreInterpState around Tcl_Eval: the result is
        // returned, the interpreter state (errorInfo etc.) is not kept.
        eval_result(self.interp.eval_global(script))
    }
}

#[cfg(test)]
mod tests_p62;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions() {
        let mut e = Evaluator::new();
        assert_eq!(e.eval("expr -64 + 144"), (TCL_OK, "80".into()));
        assert_eq!(e.eval("lindex {1 2 3 4} 0"), (TCL_OK, "1".into()));
        assert_eq!(
            e.eval("netlist get {0 0} -up -hier -quiet"),
            (TCL_ERROR, "No netlist.".into())
        );
        assert_eq!(
            e.eval("switch -glob 0 {[1,4,7] {color index 5} default {expr -1}}"),
            (TCL_OK, "-1".into())
        );
    }

    #[test]
    fn tags_substitute() {
        let mut it = Interp::new();
        let tags: TagTable = Rc::new(RefCell::new(HashMap::new()));
        tags.borrow_mut()
            .insert("page".into(), "set ::t {%1 %# %N %%}".into());
        let r = tag_callback(
            &mut it,
            &tags,
            &["xcircuit::page".into(), "a".into(), "b".into()],
            "res".into(),
        )
        .unwrap();
        assert_eq!(r, "res");
        assert_eq!(it.get_var("t").as_deref(), Some("a 3 {a b} %"));
        tags.borrow_mut().insert("page".into(), "set ::t %R".into());
        let r = tag_callback(&mut it, &tags, &["page".into()], "inv".into()).unwrap();
        assert_eq!(r, "inv");
        assert_eq!(it.get_var("t").as_deref(), Some("inv"));
    }

    fn script() -> Script {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let env = rxc_engine::Env {
            lib_dirs: vec![root.join("runtime/lib")],
        };
        let mut s = Script::new(Engine::new(env));
        let f = root.join("reference/corpus/cases/case_hier.ps");
        s.eval(&format!("xcircuit::page load {{{}}}", f.display()))
            .unwrap();
        s
    }

    #[test]
    fn reentrant_calls_do_not_panic() {
        let mut s = script();
        // the expression is evaluated while the engine is busy with "parameter make"
        let r = s.eval("xcircuit::parameter make numeric k1 {expr [xcircuit::netlist get x]}");
        assert_eq!(r.unwrap_err().message(), "Bad result from expression!");
        let r = s.eval("xcircuit::parameter make numeric k2 {expr [xcircuit::color index 5]}");
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(s.eval("xcircuit::parameter get").unwrap(), "{k2 5}");
    }

    /// Number of elements on the current page.
    fn count(s: &mut Script) -> usize {
        s.eval("llength [object parts]")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(usize::MAX)
    }

    #[test]
    fn every_change_is_undoable() {
        let mut s = script();
        let n0 = count(&mut s);
        // element creation, move and copy record undo steps (XCircuit records none)
        let h = s.eval("polygon make 2 {0 0} {10 0}").unwrap();
        assert_eq!(count(&mut s), n0 + 1);
        s.eval(&format!("move {h} {{5 5}}")).unwrap();
        s.eval("undo").unwrap();
        assert_eq!(count(&mut s), n0 + 1, "undo reverts the move only");
        s.eval("undo").unwrap();
        assert_eq!(count(&mut s), n0, "undo removes the created polygon");
        s.eval("redo").unwrap();
        assert_eq!(count(&mut s), n0 + 1);
        // a series is one undo step
        s.eval("undo series start").unwrap();
        s.eval("polygon make 2 {0 0} {0 10}").unwrap();
        s.eval("polygon make 2 {0 0} {10 10}").unwrap();
        s.eval("undo series end").unwrap();
        assert_eq!(count(&mut s), n0 + 3);
        s.eval("undo").unwrap();
        assert_eq!(count(&mut s), n0 + 1, "one undo reverts the whole series");
        // reading commands record nothing
        let before = s.engine.borrow().history_len();
        s.eval("object parts").unwrap();
        s.eval("page").unwrap();
        assert_eq!(s.engine.borrow().history_len(), before);
    }

    #[test]
    fn imported_commands_and_handles() {
        let mut s = script();
        let h = s.eval("polygon make 2 {0 0} {10 0}").unwrap();
        assert!(h.starts_with('H') && h.len() >= 9);
        assert_eq!(
            s.eval(&format!("xcircuit::polygon {h} points")).unwrap(),
            "{0 0} {10 0}"
        );
        assert_eq!(s.eval(&format!("element {h} type")).unwrap(), "Polygon");
        // imported "symbol goto" works (objv[0] is "symbol"); qualified it does nothing
        s.eval("xcircuit::deselect; xcircuit::symbol goto").unwrap();
        assert_eq!(s.eval("xcircuit::object name").unwrap(), "inv");
        // undo removes the polygon made above and returns to the view it was made in
        // (Rxcircuit records element creation; XCircuit does not)
        let parts = s.eval("llength [xcircuit::object parts]").unwrap();
        assert_eq!(
            s.eval("xcircuit::undo; llength [xcircuit::object parts]")
                .unwrap(),
            "12"
        );
        assert_ne!(parts, "12");
        assert_eq!(s.eval(&format!("catch {{element {h} type}}")).unwrap(), "1");
    }

    #[test]
    fn tags_run_after_commands() {
        let mut s = script();
        s.eval("xcircuit::tag page {set ::seen %R}").unwrap();
        assert_eq!(s.eval("xcircuit::page label").unwrap(), "inv");
        assert_eq!(s.interp.get_var("seen").as_deref(), Some("inv"));
    }
}
