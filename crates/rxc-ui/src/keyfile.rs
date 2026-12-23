// SPDX-License-Identifier: MIT
//! The user's key-binding file (`keybindings.tcl`): the user's changes to XCircuit's
//! default key bindings as `bindkey` commands, so the same lines work in `.xcircuitrc`.
//!
//! The file is the source of truth: the window loads it at startup after the defaults,
//! and the Key Bindings window ([`crate::keyedit`]) rewrites it on every edit. Only the
//! differences from the defaults are written (the defaults themselves are not copied,
//! so later changes to them still apply).
//!
//! Rewriting keeps the user's own lines and comments: the lines the window writes are
//! in one marked block at the end of the file. An edit first drops the user's own
//! simple `bindkey` lines for the key/function pairs it changes (a removed binding
//! takes its line with it instead of adding a `forget` after it), then writes into the
//! block exactly what is still needed to go from what the rest of the file does to the
//! bindings in effect. Lines that are not simple `bindkey` commands (procedures,
//! loops, other commands) are kept as they are and not interpreted.

use rxc_engine::keys::{
    binding_diff, func_to_string, key_to_string, string_to_func, string_to_key, KeyBindings,
    FUNCTION_NAMES,
};
use rxc_tcl::{format_list, is_complete, parse_list};
use std::path::{Path, PathBuf};

/// The file's name in the configuration directory.
pub const FILE_NAME: &str = "keybindings.tcl";
/// Largest file read (bytes).
pub const MAX_FILE: u64 = 1 << 20;
/// Start and end of the lines the Key Bindings window writes.
pub const BEGIN: &str = "# >>> Key Bindings window: the lines down to the end marker are rewritten by Options > Key Bindings >>>";
pub const END: &str = "# <<< end of the Key Bindings window's lines <<<";

/// Rxcircuit's configuration directory: `$XDG_CONFIG_HOME/rxcircuit` (or
/// `~/.config/rxcircuit`) on Linux and other Unix systems, `~/Library/Application
/// Support/Rxcircuit` on macOS, `%APPDATA%\Rxcircuit` on Windows.
pub fn config_dir() -> Option<PathBuf> {
    let var = |n: &str| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        return var("APPDATA").map(|d| d.join("Rxcircuit"));
    }
    if cfg!(target_os = "macos") {
        return var("HOME").map(|h| h.join("Library/Application Support/Rxcircuit"));
    }
    match var("XDG_CONFIG_HOME") {
        Some(d) if d.is_absolute() => Some(d.join("rxcircuit")),
        _ => var("HOME").map(|h| h.join(".config/rxcircuit")),
    }
}

/// Where the key-binding file is.
pub fn default_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join(FILE_NAME))
}

/// The comment a new file starts with: the syntax and the function names.
pub fn header() -> String {
    let mut s = String::from(
        "# Rxcircuit key bindings: your changes to XCircuit's default key bindings.\n\
         #\n\
         # Rxcircuit reads this file at startup, after its built-in defaults. The defaults\n\
         # are not copied here, so only your changes are listed. Options > Key Bindings\n\
         # edits this file; you can edit it by hand too, then press \"Reload from file\"\n\
         # there (or restart). Each line is an XCircuit bindkey command, so the same lines\n\
         # also work in a .xcircuitrc file:\n\
         #\n\
         #   bindkey <key> <function> [<value>]   add a binding (the key keeps its others)\n\
         #   bindkey <key> <function> forget      remove a binding, e.g. a default one\n\
         #\n\
         # Keys: a character as typed (a, A, 5, less or <), or an X key name: Return,\n\
         # Escape, Tab, BackSpace, Delete, Insert, Home, End, Prior, Next, Left, Right,\n\
         # Up, Down, space, F1 to F35, KP_0 to KP_9, KP_Add, KP_Enter. Prefixes add\n\
         # modifiers: Control_z, Alt_m, Shift_Tab, Control_Alt_q. Mouse buttons: Button1\n\
         # (left), Button2 (middle), Button3 (right), also with modifiers (Shift_Button1)\n\
         # and Hold_ for a press held longer than 0.2 s (Hold_Button1).\n\
         # A key may run several functions: the one that can run in the current mode does\n\
         # (where two can, the binding made first wins). Put names with spaces in braces:\n\
         #   bindkey F5 {Zoom In}\n\
         #   bindkey z {Zoom Out} forget\n\
         # Some functions take a value: bindkey r Rotate 15, bindkey 3 Page 3.\n\
         #\n\
         # Functions:\n",
    );
    let mut line = String::from("#  ");
    for (i, n) in FUNCTION_NAMES.iter().enumerate() {
        let item = if i + 1 < FUNCTION_NAMES.len() {
            format!(" {n},")
        } else {
            format!(" {n}")
        };
        if line.len() + item.len() > 88 {
            s.push_str(line.trim_end());
            s.push('\n');
            line = String::from("#  ");
        }
        line.push_str(&item);
    }
    s.push_str(line.trim_end());
    s.push('\n');
    s
}

/// What a simple `bindkey` line does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `bindkey <key> <function> [<value>]` (value -1 when not given).
    Add(i16),
    /// `bindkey <key> <function> forget`
    Forget,
}

/// A one-line `bindkey <key> <function> [<value>|forget]` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Simple {
    pub key: i32,
    pub function: i32,
    pub op: Op,
}

/// The `bindkey` command a line is, if it is a simple one (no substitutions, one
/// command, a known key and function).
pub fn parse_simple(line: &str) -> Option<Simple> {
    let mut t = line.trim();
    // a comment after the command: `bindkey F7 Wire ;# wires`
    if let Some((cmd, _)) = t.split_once(";#") {
        t = cmd.trim_end();
    }
    if t.is_empty() || t.starts_with('#') || t.contains(['[', '$', ';', '\\']) {
        return None;
    }
    let w = parse_list(t).ok()?;
    let cmd = w.first()?.as_str();
    if !matches!(cmd, "bindkey" | "xcircuit::bindkey" | "::xcircuit::bindkey") {
        return None;
    }
    if w.len() != 3 && w.len() != 4 {
        return None;
    }
    let key = string_to_key(w.get(1)?);
    let function = string_to_func(w.get(2)?, None);
    if key <= 0 || function < 0 {
        return None;
    }
    let op = match w.get(3).map(String::as_str) {
        None => Op::Add(-1),
        Some("forget") => Op::Forget,
        Some(v) => Op::Add(v.parse::<i16>().ok()?),
    };
    Some(Simple { key, function, op })
}

/// The commands of a file with the line each starts on (1-based): lines are joined
/// until the command is complete, so a procedure or a braced list spans lines. An
/// incomplete command at the end is returned too (it fails with its error).
pub fn commands(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut acc = String::new();
    let mut start = 0;
    for (i, l) in text.lines().enumerate() {
        if acc.is_empty() {
            start = i + 1;
        }
        acc.push_str(l);
        acc.push('\n');
        if is_complete(&acc) {
            if !acc.trim().is_empty() && !acc.trim_start().starts_with('#') {
                out.push((start, std::mem::take(&mut acc)));
            }
            acc.clear();
        }
    }
    if !acc.trim().is_empty() {
        out.push((start, acc));
    }
    out
}

/// The file's lines outside the window's block.
pub fn user_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for l in text.lines() {
        if l.trim_end() == BEGIN {
            inside = true;
        } else if inside && l.trim_end() == END {
            inside = false;
        } else if !inside {
            out.push(l.to_string());
        }
    }
    out
}

/// The bindings `base` becomes with the simple `bindkey` lines of `lines` applied in
/// order (other lines are skipped).
pub fn effect(base: &KeyBindings, lines: &[String]) -> KeyBindings {
    let mut k = base.clone();
    for s in lines.iter().filter_map(|l| parse_simple(l)) {
        match s.op {
            Op::Add(v) => {
                k.add(None, s.key, s.function, v);
            }
            Op::Forget => {
                k.remove(None, s.key, s.function);
            }
        }
    }
    k
}

/// The `bindkey` line of a binding change.
pub fn bindkey_line(key: i32, function: i32, op: Op) -> Option<String> {
    let f = func_to_string(function)?;
    let mut w = vec!["bindkey".to_string(), key_to_string(key), f.to_string()];
    match op {
        Op::Add(-1) => {}
        Op::Add(v) => w.push(v.to_string()),
        Op::Forget => w.push("forget".into()),
    }
    Some(format_list(&w))
}

/// Which key/function pairs an edit changed: the user's own simple `bindkey` lines for
/// them are dropped when the file is rewritten.
#[derive(Clone, Debug, PartialEq)]
pub enum Affected {
    Pairs(Vec<(i32, i32)>),
    /// Every binding (Reset all).
    All,
}

/// The file text after an edit: `old` (or a new file's header), with the user's lines
/// for the affected pairs dropped and the window's block rewritten so that the defaults
/// `base` plus the file give `current`.
pub fn rewrite(
    old: Option<&str>,
    base: &KeyBindings,
    current: &KeyBindings,
    aff: &Affected,
) -> String {
    let fresh = header();
    let mut lines = user_lines(old.unwrap_or(&fresh));
    lines.retain(|l| match (parse_simple(l), aff) {
        (None, _) => true,
        (Some(_), Affected::All) => false,
        (Some(s), Affected::Pairs(p)) => !p.contains(&(s.key, s.function)),
    });
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    let eff = effect(base, &lines);
    let (added, removed) = binding_diff(&eff, current);
    let mut block: Vec<String> = removed
        .iter()
        .filter_map(|&(k, f, _)| bindkey_line(k, f, Op::Forget))
        .collect();
    // the oldest first, so that the list order (and which binding wins) is the same
    block.extend(
        added
            .iter()
            .rev()
            .filter_map(|&(k, f, v)| bindkey_line(k, f, Op::Add(v))),
    );
    let mut s = lines.join("\n");
    if !s.is_empty() {
        s.push('\n');
    }
    if !block.is_empty() {
        s.push('\n');
        s.push_str(BEGIN);
        s.push('\n');
        for b in block {
            s.push_str(&b);
            s.push('\n');
        }
        s.push_str(END);
        s.push('\n');
    }
    s
}

/// Read the file: `None` if there is none.
pub fn read(path: &Path) -> Result<Option<String>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
        Ok(m) if m.len() > MAX_FILE => {
            return Err(format!("{}: larger than {MAX_FILE} bytes", path.display()))
        }
        Ok(_) => {}
    }
    std::fs::read_to_string(path)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Write the file atomically (a temporary file in the same directory, then renamed over
/// it), creating the directory.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(err)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| FILE_NAME.to_string());
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, text) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        err(e)
    })
}

/// Open a file or folder with the system's default application.
pub fn open_with_system(path: &Path) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/c", "start", ""]);
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    c.arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot open {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_lines() {
        let z = string_to_key("z");
        let zin = string_to_func("Zoom In", None);
        assert_eq!(
            parse_simple("bindkey z {Zoom In}"),
            Some(Simple {
                key: z,
                function: zin,
                op: Op::Add(-1)
            })
        );
        assert_eq!(
            parse_simple("  xcircuit::bindkey z {Zoom In} forget").map(|s| s.op),
            Some(Op::Forget)
        );
        assert_eq!(
            parse_simple("bindkey r Rotate 15").map(|s| s.op),
            Some(Op::Add(15))
        );
        assert_eq!(
            parse_simple("bindkey z {Zoom In} ;# my zoom").map(|s| s.function),
            Some(zin)
        );
        for bad in [
            "# bindkey z Wire",
            "bindkey z",
            "bindkey z Nonsense",
            "bindkey [k] Wire",
            "bindkey z Wire x",
            "puts hi",
            "bindkey {z Wire",
        ] {
            assert_eq!(parse_simple(bad), None, "{bad}");
        }
        assert_eq!(
            bindkey_line(z, zin, Op::Forget).as_deref(),
            Some("bindkey z {Zoom In} forget")
        );
        assert_eq!(
            bindkey_line(
                string_to_key("Shift_Button3"),
                string_to_func("Pan", None),
                Op::Add(2)
            )
            .as_deref(),
            Some("bindkey Shift_Button3 Pan 2")
        );
    }

    #[test]
    fn commands_span_lines() {
        let t = "# c\nbindkey a Box\nproc p {} {\n  puts x\n}\n\nbindkey {b Wire\n";
        let c = commands(t);
        assert_eq!(c.len(), 3, "{c:?}");
        assert_eq!(c[0].0, 2);
        assert_eq!(c[1].0, 3);
        assert!(c[1].1.contains("puts x"));
        assert_eq!(c[2].0, 7);
    }

    #[test]
    fn header_is_comments() {
        let h = header();
        assert!(h.lines().all(|l| l.starts_with('#')));
        assert!(h.contains("Text Delete Param") && h.contains("forget"));
        assert!(commands(&h).is_empty());
    }

    #[test]
    fn rewrite_keeps_user_lines() {
        let base = KeyBindings::defaults();
        let mut cur = base.clone();
        let f5 = string_to_key("F5");
        let zin = string_to_func("Zoom In", None);
        let undo = string_to_func("Undo", None);
        cur.add(None, f5, zin, -1);
        let old = "# mine\nbindkey F5 {Zoom In}\nproc keep {} {}\n";
        // nothing changed by the window: the user's line already does it
        let t = rewrite(Some(old), &base, &cur, &Affected::Pairs(vec![]));
        assert_eq!(t, old);
        // the user removes F5 in the window: the line goes, the comment stays
        cur.remove(None, f5, zin);
        let t = rewrite(Some(old), &base, &cur, &Affected::Pairs(vec![(f5, zin)]));
        assert_eq!(t, "# mine\nproc keep {} {}\n");
        // removing a default: a forget line in the block
        cur.remove(None, b'u' as i32, undo);
        let t = rewrite(
            Some(&t),
            &base,
            &cur,
            &Affected::Pairs(vec![(b'u' as i32, undo)]),
        );
        assert!(t.starts_with("# mine\nproc keep {} {}\n\n# >>>"), "{t}");
        assert!(t.contains("\nbindkey u Undo forget\n"), "{t}");
        assert_eq!(effect(&base, &user_lines(&t)), base);
        assert_eq!(
            effect(&base, &t.lines().map(str::to_string).collect::<Vec<_>>()),
            cur
        );
        // back to the defaults: no block
        let t = rewrite(Some(&t), &base, &base, &Affected::All);
        assert_eq!(t, "# mine\nproc keep {} {}\n");
        // a new file starts with the header
        let t = rewrite(None, &base, &cur, &Affected::All);
        assert!(t.starts_with("# Rxcircuit key bindings"));
    }

    /// Deterministic fuzz: arbitrary text through the line parsers and the rewrite
    /// never panics, and the rewritten file's own lines read back to the bindings.
    #[test]
    fn fuzz_parsers_and_rewrite() {
        let words = [
            "bindkey",
            "xcircuit::bindkey",
            "z",
            "Control_z",
            "Shift_Button3",
            "{Zoom In}",
            "Wire",
            "forget",
            "15",
            "-1",
            "{",
            "}",
            "[",
            "$x",
            ";#",
            "#",
            "\\",
            "\n",
            " ",
            "\"",
            "proc",
            "\u{e9}",
            "99999",
            "Nonsense",
            BEGIN,
            END,
        ];
        let base = KeyBindings::defaults();
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..(x % 12) {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let w = words[(x >> 7) as usize % words.len()];
                text.push_str(w);
                text.push(if x % 3 == 0 { '\n' } else { ' ' });
            }
            let _ = commands(&text);
            for l in text.lines() {
                let _ = parse_simple(l);
            }
            let cur = effect(&base, &text.lines().map(str::to_string).collect::<Vec<_>>());
            let out = rewrite(Some(&text), &base, &cur, &Affected::Pairs(vec![]));
            let lines: Vec<String> = out.lines().map(str::to_string).collect();
            let (a, r) = binding_diff(&cur, &effect(&base, &lines));
            assert!(a.is_empty() && r.is_empty(), "{text:?}");
        }
    }
}
