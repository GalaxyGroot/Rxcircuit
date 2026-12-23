// SPDX-License-Identifier: MIT
//! The in-process document session: one `rxc_script::Script` (a Tcl interpreter with the
//! `xcircuit::` commands on one engine), shared by every tool, so `eval_tcl`,
//! `run_function`, `run_menu` and `undo`/`redo` act on the same document and every change
//! is undoable (decision D6).
//!
//! The interpreter is guarded for use over stdio: `puts` to stdout/stderr is captured
//! (stdout is the JSON-RPC channel), reading stdin is refused, `exit` and `quit` are
//! refused, long `after` sleeps are refused, and one evaluation may run at most
//! [`STEP_LIMIT`] commands.

use rxc_engine::{Engine, Env};
use rxc_script::{InterpEval, Script};
use rxc_tcl::{Interp, TclError};
use std::cell::RefCell;
use std::rc::Rc;

/// Most Tcl commands one tool call may run (stops runaway loops).
pub const STEP_LIMIT: u64 = 20_000_000;
/// Most bytes of printed output kept per tool call.
pub const MAX_OUTPUT: usize = 1 << 20;
/// Longest `after <ms>` sleep allowed.
pub const MAX_SLEEP_MS: i64 = 10_000;

/// Message for the commands that would end the server.
pub const EXIT_REFUSED: &str =
    "exit, quit and quitnocheck are disabled for remote clients (they would end the MCP server)";

#[derive(Default)]
struct OutBuf {
    text: String,
    truncated: bool,
}

impl OutBuf {
    fn push(&mut self, s: &str) {
        if self.truncated {
            return;
        }
        let room = MAX_OUTPUT.saturating_sub(self.text.len());
        if s.len() <= room {
            self.text.push_str(s);
        } else {
            let mut cut = room;
            while cut > 0 && !s.is_char_boundary(cut) {
                cut -= 1;
            }
            self.text.push_str(s.get(..cut).unwrap_or(""));
            self.text.push_str("\n[output truncated]\n");
            self.truncated = true;
        }
    }
}

/// Result of an evaluation: the Tcl result (or error message) and the printed output
/// (`puts` output followed by XCircuit's messages).
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluated {
    pub ok: bool,
    pub result: String,
    pub output: String,
}

/// One document session.
pub struct Session {
    pub script: Script,
    out: Rc<RefCell<OutBuf>>,
}

fn refuse(msg: &'static str) -> rxc_tcl::CmdFn {
    Rc::new(move |_it: &mut Interp, _a: &[String]| Err(TclError::msg(msg)))
}

impl Session {
    pub fn new(env: Env) -> Session {
        let mut script = Script::new(Engine::new(env));
        let out = Rc::new(RefCell::new(OutBuf::default()));
        let sink = out.clone();
        script
            .interp
            .set_output(Box::new(move |_chan: &str, text: &str| {
                sink.borrow_mut().push(text);
            }));
        script.interp.set_step_limit(Some(STEP_LIMIT));
        install_guards(&mut script.interp);
        // Defaults of the Tk wrapper's options used by menu scripts (wrapper.tcl).
        let _ = script.interp.eval_global(
            "if {![info exists ::XCOps(forcenets)]} {set ::XCOps(forcenets) 0}\n\
             if {![info exists ::XCOps(spiceend)]} {set ::XCOps(spiceend) true}",
        );
        Session { script, out }
    }

    fn log_len(&self) -> usize {
        self.script
            .engine
            .try_borrow()
            .map(|e| e.doc.log.len())
            .unwrap_or(0)
    }

    /// The engine messages since `start`, and the log cleared (so it does not grow over
    /// a long session).
    fn take_messages(&mut self, start: usize) -> String {
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return String::new();
        };
        let from = if e.doc.log.len() >= start { start } else { 0 };
        let mut s = String::new();
        for m in e.doc.log.get(from..).unwrap_or_default() {
            s.push_str(m.trim_end_matches('\n'));
            s.push('\n');
        }
        e.doc.log.clear();
        s
    }

    fn finish(&mut self, start: usize, r: Result<String, TclError>) -> Evaluated {
        let msgs = self.take_messages(start);
        let mut out = std::mem::take(&mut *self.out.borrow_mut());
        out.push(&msgs);
        let (ok, result) = match r {
            Ok(v) => (true, v),
            Err(TclError::Exit(_)) => (false, EXIT_REFUSED.to_string()),
            Err(e) => (false, e.message()),
        };
        Evaluated {
            ok,
            result,
            output: out.text,
        }
    }

    /// Evaluate a script at the global level.
    pub fn eval(&mut self, script: &str) -> Evaluated {
        let start = self.log_len();
        *self.out.borrow_mut() = OutBuf::default();
        let r = self.script.eval(script);
        self.finish(start, r)
    }

    /// Call one command with already-separated words (no quoting needed: file names and
    /// other data are passed as words, never parsed as Tcl).
    pub fn call(&mut self, words: &[&str]) -> Evaluated {
        let start = self.log_len();
        *self.out.borrow_mut() = OutBuf::default();
        let w: Vec<String> = words.iter().map(|s| s.to_string()).collect();
        let r = self.script.interp.call(&w);
        self.finish(start, r)
    }

    /// Run `f` with the engine and an expression evaluator on the session's interpreter
    /// (for exports and rendering). `None` if the engine is busy.
    pub fn with_engine<T>(
        &mut self,
        f: impl FnOnce(&mut Engine, &mut dyn rxc_model::params::ExprEval) -> T,
    ) -> Option<T> {
        let start = self.log_len();
        let r = {
            let Ok(mut e) = self.script.engine.try_borrow_mut() else {
                return None;
            };
            let mut ev = InterpEval(&mut self.script.interp);
            f(&mut e, &mut ev)
        };
        // keep the log bounded; messages of exports are not reported
        let _ = self.take_messages(start);
        Some(r)
    }
}

/// Replace the commands that would end the server or read its stdin.
fn install_guards(it: &mut Interp) {
    for name in [
        "exit",
        "quit",
        "quitnocheck",
        "xcircuit::quit",
        "xcircuit::quitnocheck",
    ] {
        it.register(name, refuse(EXIT_REFUSED));
    }
    let _ = it.eval_global("namespace eval ::rxc_mcp {}");
    for name in ["gets", "read", "chan"] {
        let saved = format!("::rxc_mcp::{name}");
        if it.eval_global(&format!("rename ::{name} {saved}")).is_err() {
            continue;
        }
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            if a.iter().skip(1).any(|w| w == "stdin") {
                return Err(TclError::msg(
                    "stdin is the MCP channel: reading it is disabled for remote clients",
                ));
            }
            let mut w = Vec::with_capacity(a.len());
            w.push(saved.clone());
            w.extend(a.iter().skip(1).cloned());
            it.call(&w)
        });
        it.register(name, f);
    }
    if it.eval_global("rename ::after ::rxc_mcp::after").is_ok() {
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            if a.len() == 2 {
                if let Some(ms) = a.get(1).and_then(|s| s.trim().parse::<i64>().ok()) {
                    if ms > MAX_SLEEP_MS {
                        return Err(TclError::msg(format!(
                            "after: sleeps longer than {MAX_SLEEP_MS} ms are disabled for remote clients"
                        )));
                    }
                }
            }
            let mut w = Vec::with_capacity(a.len());
            w.push("::rxc_mcp::after".to_string());
            w.extend(a.iter().skip(1).cloned());
            it.call(&w)
        });
        it.register("after", f);
    }
}
