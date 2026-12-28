// SPDX-License-Identifier: MIT
//! `rxcircuit run <script.tcl> [args...]` and `rxcircuit eval '<tcl>'`: XCircuit's Tcl
//! scripting in batch, as the C `xcircdnull` program runs a script (no window).
//!
//! The interpreter is an [`rxc_script::Script`] (every `xcircuit::` command) on an
//! engine started up like XCircuit. A script may also `source` XCircuit's own
//! `xcircuit.tcl` (with `-nowrapper` in `::argv`, as `reference/tools/gen_scripts.tcl`
//! does): `load .../xcircuit.so` then provides the `Xcircuit` package, and
//! `xcircuit::start` restarts the engine on the library directory the script set in
//! `::env(XCIRCUIT_LIB_DIR)` and reads the user's `.xcircuitrc`, as `xctcl_start` does.

use rxc_engine::{Engine, Env};
use rxc_script::Script;
use rxc_tcl::{Interp, TclError};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

/// Native stack of the interpreter thread and the part rxc-tcl may use: enough for Tcl's
/// 1000 nested proc levels in a debug build (see crates/rxc-tcl/README.md).
pub const STACK: usize = 256 << 20;
const STACK_BUDGET: usize = 200 << 20;

/// What to evaluate.
pub enum Job {
    /// A script file with its arguments (`::argv0`, `::argv`, `::argc`).
    File(String, Vec<String>),
    /// A script given on the command line.
    Text(String),
}

/// Run `job` on its own thread (big stack) and return the process exit code.
pub fn run(env: Env, job: Job) -> ExitCode {
    match run_status(env, job, false) {
        Some((code, _)) => ExitCode::from(exit_byte(code)),
        None => {
            eprintln!("rxcircuit: the script thread failed");
            ExitCode::FAILURE
        }
    }
}

/// Run `job` on its own thread; the exit status and, with `capture`, what the script
/// printed (stdout and stderr interleaved, as a shell's `>log 2>&1` gets it) instead of
/// printing it. `None` if the thread could not run.
pub fn run_status(env: Env, job: Job, capture: bool) -> Option<(i32, String)> {
    let h = std::thread::Builder::new()
        .name("tcl".into())
        .stack_size(STACK)
        .spawn(move || run_here(env, job, capture));
    h.ok()?.join().ok()
}

/// Tcl's exit status as the operating system keeps it (the low byte).
fn exit_byte(code: i32) -> u8 {
    (code & 0xff) as u8
}

/// A new interpreter with the `xcircuit::` commands on a started-up engine and the
/// batch helpers (`load`, the `xcircuit::start` restart).
pub fn new_script(env: Env) -> Script {
    let mut s = Script::new(Engine::new(env));
    s.interp.set_stack_budget(STACK_BUDGET);
    let _ = s.interp.set_var("tcl_interactive", "0");
    install_load(&mut s.interp);
    install_start(&mut s);
    s
}

/// Evaluate `job`; returns the exit status (`exit N`, 0 at the end, 1 after an error)
/// and the captured output (empty unless `capture`).
fn run_here(env: Env, job: Job, capture: bool) -> (i32, String) {
    let mut s = new_script(env);
    let log = Rc::new(RefCell::new(String::new()));
    if capture {
        let l = log.clone();
        s.interp
            .set_output(Box::new(move |_chan: &str, text: &str| {
                if let Ok(mut b) = l.try_borrow_mut() {
                    if b.len() < MAX_LOG {
                        b.push_str(text);
                    }
                }
            }));
    }
    let emit = |text: String, err: bool| {
        if capture {
            if let Ok(mut b) = log.try_borrow_mut() {
                b.push_str(&text);
                b.push('\n');
            }
        } else if err {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    };
    let r = match job {
        Job::File(path, args) => {
            let _ = s.interp.set_var("argv0", &path);
            let _ = s.interp.set_var("argv", &rxc_tcl::format_list(&args));
            let _ = s.interp.set_var("argc", &args.len().to_string());
            let cmd = rxc_tcl::format_list(&["source".to_string(), path.clone()]);
            s.eval(&cmd)
        }
        Job::Text(text) => {
            let r = s.eval(&text);
            if let Ok(v) = &r {
                if !v.is_empty() {
                    emit(v.clone(), false);
                }
            }
            r
        }
    };
    let code = match r {
        Ok(_) => 0,
        Err(TclError::Exit(c)) => c,
        Err(e) => {
            let info = s.interp.get_var("errorInfo").unwrap_or_default();
            let info = if info.is_empty() {
                e.error_info()
            } else {
                info
            };
            emit(if info.is_empty() { e.message() } else { info }, true);
            1
        }
    };
    let text = log.try_borrow().map(|b| b.clone()).unwrap_or_default();
    (code, text)
}

/// Largest captured output kept (`run_status` with `capture`).
const MAX_LOG: usize = 16 << 20;

/// `load <file> ?package?`: binary extensions cannot be loaded, except XCircuit's own
/// library (`xcircuit.so`/`.dll`/`.dylib`), whose commands are already present: loading
/// it leaves them in `::xcircuit` only and provides the `Xcircuit` package, as
/// `Xcircuit_Init` does.
fn install_load(it: &mut Interp) {
    it.register_fn("load", |it: &mut Interp, a: &[String]| {
        let Some(file) = a.get(1) else {
            return Err(TclError::msg(
                "wrong # args: should be \"load ?-global? ?-lazy? ?--? fileName ?prefix? ?interp?\"",
            ));
        };
        let stem = Path::new(file)
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let pkg = a.get(2).map(|p| p.to_ascii_lowercase());
        if stem == "xcircuit" || stem == "libxcircuit" || pkg.as_deref() == Some("xcircuit") {
            // Xcircuit_Init creates the commands in ::xcircuit only; xcircuit.tcl then
            // imports them with `pushnamespace` (which warns about names already global).
            it.eval_global(&format!(
                "namespace forget ::xcircuit::*; package provide Xcircuit {}",
                rxc_model::PROG_VERSION
            ))?;
            return Ok(String::new());
        }
        Err(TclError::msg(format!(
            "couldn't load library \"{file}\": binary extensions are not supported by Rxcircuit"
        )))
    });
}

/// The library directory a script asked for: `::env(XCIRCUIT_LIB_DIR)`, else the global
/// `XCIRCUIT_LIB_DIR` (xcircuit.tcl sets both).
fn script_lib_dir(it: &Interp) -> Option<PathBuf> {
    let d = it
        .get_var("env(XCIRCUIT_LIB_DIR)")
        .or_else(|| it.get_var("XCIRCUIT_LIB_DIR"))?;
    let p = PathBuf::from(d);
    p.is_dir().then_some(p)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

// Ported from xcircuit src/tclxcircuit.c (loadrcfile): the rc file search order.
/// `.xcircuitrc-<version>` in the current directory, then in `$HOME`, then
/// `.xcircuitrc` in the current directory, then in `$HOME`.
fn find_rcfile(home: Option<&str>) -> Option<PathBuf> {
    let versioned = format!(".xcircuitrc-{}", rxc_model::PROG_VERSION);
    let mut cands = vec![PathBuf::from(&versioned)];
    if let Some(h) = home {
        cands.push(Path::new(h).join(&versioned));
    }
    cands.push(PathBuf::from(".xcircuitrc"));
    if let Some(h) = home {
        cands.push(Path::new(h).join(".xcircuitrc"));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Wrap `xcircuit::start`: restart the engine when the script points
/// `XCIRCUIT_LIB_DIR` elsewhere, run the user's rc file, then the original command.
fn install_start(s: &mut Script) {
    if s.interp
        .eval("rename ::xcircuit::start ::xcircuit::__rxc_start")
        .is_err()
    {
        return;
    }
    let engine: Rc<RefCell<Engine>> = s.engine.clone();
    s.interp
        .register_fn("xcircuit::start", move |it: &mut Interp, a: &[String]| {
            // Fprintf(stdout, ...) is `puts -nonewline stdout` in the Tcl build
            let _ = it.eval_global("puts stdout {Starting xcircuit under Tcl interpreter}");
            if let Some(dir) = script_lib_dir(it) {
                let current = engine
                    .try_borrow()
                    .ok()
                    .and_then(|e| e.env.lib_dirs.first().cloned());
                if !current.is_some_and(|c| same_dir(&c, &dir)) {
                    let fresh = Engine::new(Env {
                        lib_dirs: vec![dir.clone()],
                    });
                    match engine.try_borrow_mut() {
                        Ok(mut e) => *e = fresh,
                        Err(_) => return Err(TclError::msg("xcircuit::start: engine busy")),
                    }
                    let d = dir.to_string_lossy().to_string();
                    let _ = it.set_var("XCIRCUIT_LIB_DIR", &d);
                }
            }
            let home = it.get_var("env(HOME)");
            if let Some(rc) = find_rcfile(home.as_deref()) {
                let cmd = rxc_tcl::format_list(&[
                    "source".to_string(),
                    rc.to_string_lossy().to_string(),
                ]);
                if let Err(e) = it.eval_global(&cmd) {
                    let msg = rxc_tcl::format_list(&[
                        "puts".to_string(),
                        "stderr".to_string(),
                        format!(
                            "Encountered error in startup file.{}\nRunning default startup script instead.",
                            e.message()
                        ),
                    ]);
                    let _ = it.eval_global(&msg);
                }
            }
            let mut words = vec!["::xcircuit::__rxc_start".to_string()];
            words.extend(a.iter().skip(1).cloned());
            it.call(&words)
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_truncate() {
        assert_eq!(exit_byte(256), 0);
        assert_eq!(exit_byte(3), 3);
        assert_eq!(exit_byte(-1), 255);
    }

    #[test]
    fn no_rcfile_in_missing_home() {
        let here = Path::new(".xcircuitrc").is_file()
            || Path::new(&format!(".xcircuitrc-{}", rxc_model::PROG_VERSION)).is_file();
        assert_eq!(find_rcfile(Some("/nonexistent/home")).is_some(), here);
    }
}
