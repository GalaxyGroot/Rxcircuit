// SPDX-License-Identifier: MIT
//! The built-in commands.

pub(crate) mod control;
pub(crate) mod dict;
pub(crate) mod info;
pub(crate) mod io;
pub(crate) mod lists;
pub(crate) mod strings;

use crate::interp::Interp;
use crate::{TclError, TclResult};
use std::rc::Rc;

pub const PATCHLEVEL: &str = "8.6.13";
pub const VERSION: &str = "8.6";

pub(crate) type Builtin = fn(&mut Interp, &[String]) -> TclResult;

pub(crate) fn reg(it: &mut Interp, name: &str, f: Builtin) {
    it.register(name, Rc::new(f));
}

/// Join a list of names as Tcl does in error messages: "a, b, or c".
pub(crate) fn one_of(items: &[&str]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].to_string(),
        2 => format!("{} or {}", items[0], items[1]),
        n => format!("{}, or {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

/// Tcl_GetIndexFromObj: exact match or unique prefix.
pub(crate) fn get_index<'a>(
    word: &str,
    table: &[&'a str],
    what: &str,
) -> Result<&'a str, TclError> {
    if let Some(x) = table.iter().find(|t| **t == word) {
        return Ok(x);
    }
    if !word.is_empty() {
        let m: Vec<&&str> = table.iter().filter(|t| t.starts_with(word)).collect();
        if m.len() == 1 {
            return Ok(m[0]);
        }
    }
    let kind = if what == "subcommand" {
        "unknown or ambiguous subcommand"
    } else if m_ambiguous(word, table) {
        "ambiguous"
    } else {
        "bad"
    };
    let what2 = if what == "subcommand" { "" } else { what };
    let head = if what2.is_empty() {
        format!("{kind} \"{word}\"")
    } else {
        format!("{kind} {what2} \"{word}\"")
    };
    Err(TclError::with_code(
        format!("{head}: must be {}", one_of(table)),
        format!(
            "TCL LOOKUP INDEX {} {}",
            what,
            crate::list::quote_element(word)
        ),
    ))
}

fn m_ambiguous(word: &str, table: &[&str]) -> bool {
    !word.is_empty() && table.iter().filter(|t| t.starts_with(word)).count() > 1
}

pub(crate) fn register_all(it: &mut Interp) {
    control::register(it);
    lists::register(it);
    dict::register(it);
    strings::register(it);
    info::register(it);
    io::register(it);
    init_globals(it);
}

fn init_globals(it: &mut Interp) {
    let _ = it.set_var("tcl_version", VERSION);
    let _ = it.set_var("tcl_patchLevel", PATCHLEVEL);
    let _ = it.set_var("tcl_interactive", "0");
    let _ = it.set_var("tcl_library", "");
    let _ = it.set_var("auto_path", "");
    let _ = it.set_var("errorInfo", "");
    let _ = it.set_var("errorCode", "NONE");
    let _ = it.set_var("argv0", "");
    let _ = it.set_var("argv", "");
    let _ = it.set_var("argc", "0");
    let os = std::env::consts::OS;
    let (platform, osname) = match os {
        "windows" => ("windows", "Windows NT"),
        "macos" => ("unix", "Darwin"),
        "linux" => ("unix", "Linux"),
        o => ("unix", o),
    };
    let _ = it.set_var("tcl_platform(platform)", platform);
    let _ = it.set_var("tcl_platform(os)", osname);
    let _ = it.set_var("tcl_platform(osVersion)", "");
    let _ = it.set_var("tcl_platform(machine)", std::env::consts::ARCH);
    let _ = it.set_var(
        "tcl_platform(byteOrder)",
        if cfg!(target_endian = "little") {
            "littleEndian"
        } else {
            "bigEndian"
        },
    );
    let _ = it.set_var("tcl_platform(wordSize)", "8");
    let _ = it.set_var("tcl_platform(pointerSize)", "8");
    let _ = it.set_var("tcl_platform(engine)", "rxc-tcl");
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default();
    let _ = it.set_var("tcl_platform(user)", &user);
    for (k, v) in std::env::vars() {
        let _ = it.set_var(&format!("env({k})"), &v);
    }
}
