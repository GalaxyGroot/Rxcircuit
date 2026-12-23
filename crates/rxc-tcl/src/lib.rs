// SPDX-License-Identifier: MIT
//! rxc-tcl: a pure-Rust interpreter for the core Tcl 8.6 language (no Tk).
//!
//! Values are plain strings. The interpreter is safe for untrusted scripts: it never
//! panics, limits recursion depth, string sizes and (optionally) the number of commands,
//! and `exec`, pipes and sockets are disabled unless the host turns them on.
//!
//! ```
//! let mut interp = rxc_tcl::Interp::new();
//! assert_eq!(interp.eval("set x 3; expr {$x * 2}").ok().as_deref(), Some("6"));
//! ```

mod cmds;
mod expr;
mod format;
mod glob;
mod interp;
mod list;
mod parse;
mod regex;
mod value;

pub use interp::Interp;
pub use list::{format_list, parse_list};
pub use parse::is_complete;
pub use value::parse_int;

use std::fmt;

/// A command implementation. `args[0]` is the command name as invoked.
pub type CmdFn = std::rc::Rc<dyn Fn(&mut Interp, &[String]) -> Result<String, TclError>>;

/// Largest string a script may build (string repeat, append, format, ...): 64 MiB.
pub const MAX_STRING: usize = 64 << 20;

/// The non-OK outcomes of evaluating Tcl code.
#[derive(Debug, Clone, PartialEq)]
pub enum TclError {
    /// TCL_ERROR: `msg` is the result, `info` the errorInfo trace built so far (empty
    /// until the first enclosing command adds to it), `code` the errorCode.
    Error {
        msg: String,
        info: String,
        code: String,
    },
    /// TCL_RETURN from `return`: `code` is the `-code` value, `level` the remaining
    /// `-level`, `opts` any other options (`-errorinfo`, `-errorcode`, user options).
    Return {
        value: String,
        code: i32,
        level: i32,
        opts: Vec<(String, String)>,
    },
    /// TCL_BREAK.
    Break,
    /// TCL_CONTINUE.
    Continue,
    /// Any other (user-defined) return code with its result.
    Other { code: i32, value: String },
    /// The script called `exit` with this status. Not caught by `catch`.
    Exit(i32),
}

impl TclError {
    /// A plain error with errorCode `NONE`.
    pub fn msg(m: impl Into<String>) -> TclError {
        TclError::Error {
            msg: m.into(),
            info: String::new(),
            code: "NONE".into(),
        }
    }

    /// An error with an explicit errorCode (a Tcl list, e.g. `ARITH DIVZERO {divide by zero}`).
    pub fn with_code(m: impl Into<String>, code: impl Into<String>) -> TclError {
        TclError::Error {
            msg: m.into(),
            info: String::new(),
            code: code.into(),
        }
    }

    /// The result text: the error message, the returned value, or a description.
    pub fn message(&self) -> String {
        match self {
            TclError::Error { msg, .. } => msg.clone(),
            TclError::Return { value, .. } => value.clone(),
            TclError::Break => "invoked \"break\" outside of a loop".into(),
            TclError::Continue => "invoked \"continue\" outside of a loop".into(),
            TclError::Other { value, .. } => value.clone(),
            TclError::Exit(c) => format!("exit {c}"),
        }
    }

    /// The Tcl return code (1 error, 2 return, 3 break, 4 continue, ...). `Exit` gives -1.
    pub fn code(&self) -> i32 {
        match self {
            TclError::Error { .. } => 1,
            TclError::Return { .. } => 2,
            TclError::Break => 3,
            TclError::Continue => 4,
            TclError::Other { code, .. } => *code,
            TclError::Exit(_) => -1,
        }
    }

    /// The errorInfo trace for an error (the message if no trace was built).
    pub fn error_info(&self) -> String {
        match self {
            TclError::Error { msg, info, .. } => {
                if info.is_empty() {
                    msg.clone()
                } else {
                    info.clone()
                }
            }
            other => other.message(),
        }
    }
}

impl fmt::Display for TclError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for TclError {}

/// Shorthand used throughout the crate.
pub(crate) type TclResult = Result<String, TclError>;

/// `wrong # args: should be "..."`.
pub(crate) fn wrong_args(usage: &str) -> TclError {
    TclError::with_code(
        format!("wrong # args: should be \"{usage}\""),
        "TCL WRONGARGS",
    )
}
