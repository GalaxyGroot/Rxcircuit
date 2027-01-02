// SPDX-License-Identifier: MIT
//! `.rxcircuitrc`, the window's startup file in the user's home folder: Tcl run at
//! every launch, after XCircuit's defaults and before the key-binding file.
//!
//! It is read from the home folder only: a startup file in the current folder would run
//! for anyone who opened Rxcircuit among someone else's drawings. Besides ordinary Tcl
//! it has commands of its own, `toolbar left|right` and `keybindings <file>`
//! ([`crate::Core::load_rcfile`]), and the line `simulator <path of rsvsim>`
//! ([`rxc_script::sim`]).

use std::path::{Path, PathBuf};

/// The file's name.
pub const FILE_NAME: &str = rxc_script::sim::RC_FILE;

pub use rxc_script::sim::home;

/// Where the startup file is.
pub fn default_path() -> Option<PathBuf> {
    home().map(|h| h.join(FILE_NAME))
}

/// The file a `keybindings` line names: `~/` is the home folder, and a relative path is
/// relative to the startup file's folder (never to the current one).
pub fn resolve(name: &str, rc: &Path) -> PathBuf {
    if let (Some(rest), Some(h)) = (name.strip_prefix("~/"), home()) {
        return h.join(rest);
    }
    match rc.parent() {
        Some(d) => d.join(name),
        None => PathBuf::from(name),
    }
}

/// The file a new user gets. `keys` is where the key bindings are by default.
pub fn template(keys: &str) -> String {
    format!(
        "# Rxcircuit startup settings, read at every launch. This is a Tcl script.\n\
         \n\
         # Key bindings: the default file is\n\
         #   {keys}\n\
         # To use your own file, remove the \"#\" below and set its path (use forward\n\
         # slashes, and braces around a path with spaces).\n\
         # keybindings ~/my-keybindings.tcl\n\
         \n\
         # Toolbar side: left or right (Options > Toolbar changes this line)\n\
         toolbar right\n\
         \n\
         # Undo steps to keep, 1 to 30 (Options > Undo Steps changes this line)\n\
         undo limit {undo}\n\
         \n\
         # rSVsim, which runs the simulations (Simulate > Simulator Settings changes this\n\
         # line). Without one, the variable RSVSIM and then PATH are used.\n\
         # simulator /path/to/rsvsim\n\
         \n\
         # The symbols of a PDK such as sky130 (File > Load PDK Symbols): remove the \"#\"\n\
         # and set the folder the PDKs are in, to have them at every start\n\
         # loadpdk D:/pdks\n",
        undo = rxc_engine::UNDO_DEFAULT
    )
}

/// `text` with its toolbar line set to the side: the last `toolbar` line is replaced,
/// or one is added. Every other line stays.
pub fn with_toolbar(text: &str, left: bool) -> String {
    let line = if left {
        "toolbar left"
    } else {
        "toolbar right"
    };
    with_line(text, line, |l| {
        l.split_whitespace().next() == Some("toolbar")
    })
}

/// `text` with its `undo limit` line set to `n` steps.
pub fn with_undo_limit(text: &str, n: usize) -> String {
    with_line(text, &format!("undo limit {n}"), |l| {
        let mut w = l.split_whitespace();
        let cmd = w.next().map(|c| c.trim_start_matches("::"));
        matches!(cmd, Some("undo" | "xcircuit::undo")) && w.next() == Some("limit")
    })
}

/// `text` with its `simulator` line set to `path`; an empty path takes the line away.
pub fn with_simulator(text: &str, path: &str) -> String {
    let is = |l: &str| rxc_script::sim::simulator_line(l).is_some();
    if path.is_empty() {
        let mut out: String = text
            .lines()
            .filter(|l| !is(l))
            .collect::<Vec<_>>()
            .join("\n");
        out.push('\n');
        return out;
    }
    with_line(text, &format!("simulator {path}"), is)
}

/// `text` with the last line that `is` one of its kind replaced, or `line` added.
fn with_line(text: &str, line: &str, is: impl Fn(&str) -> bool) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    match lines.iter().rposition(|l| is(l)) {
        Some(k) => {
            if let Some(l) = lines.get_mut(k) {
                *l = line;
            }
        }
        None => lines.push(line),
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}
