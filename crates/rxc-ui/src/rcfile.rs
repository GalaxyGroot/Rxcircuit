// SPDX-License-Identifier: MIT
//! `.rxcircuitrc`, the window's startup file in the user's home folder: Tcl run at
//! every launch, after XCircuit's defaults and before the key-binding file.
//!
//! It is read from the home folder only: a startup file in the current folder would run
//! for anyone who opened Rxcircuit among someone else's drawings. Besides ordinary Tcl
//! it has two commands of its own, `toolbar left|right` and `keybindings <file>`
//! ([`crate::Core::load_rcfile`]).

use std::path::{Path, PathBuf};

/// The file's name.
pub const FILE_NAME: &str = ".rxcircuitrc";

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    let var = |n: &str| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("USERPROFILE").or_else(|| var("HOME"))
    } else {
        var("HOME")
    }
}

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
         toolbar right\n"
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
    let mut lines: Vec<&str> = text.lines().collect();
    let is_toolbar = |l: &&str| l.split_whitespace().next() == Some("toolbar");
    match lines.iter().rposition(is_toolbar) {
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
