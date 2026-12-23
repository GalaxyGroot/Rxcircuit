// SPDX-License-Identifier: MIT
//! Helpers shared by the CLI tests: the built binary, scratch directories, and the
//! normalization `reference/tools/refcheck.py` applies before comparing outputs.
#![allow(dead_code, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn bin() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rxcircuit"));
    c.env(
        "XCIRCUIT_LIB_DIR",
        plain(root().join("runtime/lib").canonicalize().unwrap()),
    );
    c
}

pub fn run(args: &[&str]) -> Output {
    bin().args(args).output().unwrap()
}

pub fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

pub fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rxc_cli_{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    plain(d.canonicalize().unwrap())
}

/// Without the `\\?\` prefix `canonicalize` adds on Windows: such a path takes no `/`.
pub fn plain(p: PathBuf) -> PathBuf {
    match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) => PathBuf::from(s),
        None => p,
    }
}

/// refcheck.py's `_RULES` (creation date, program version, %%Title directory, Tcl clock
/// dates) and CRLF, line by line. Colors are compared (the reference has the batch-mode
/// color fix); only colors the C `svg_blendcolor` prints from uninitialized memory (more
/// than 6 hex digits) are masked, as crates/rxc-render/tests/svg_reference.rs accepts.
pub fn normalize(data: &[u8]) -> String {
    let s = String::from_utf8_lossy(data).replace("\r\n", "\n");
    let mut out = String::with_capacity(s.len());
    for line in s.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        let mut l = body.to_string();
        if l.starts_with("%%CreationDate:") {
            l = "%%CreationDate: <DATE>".into();
        } else if let Some(rest) = l.strip_prefix("%%Title:") {
            let t = rest.trim_start();
            let ws = &rest[..rest.len() - t.len()];
            let base = t.rsplit('/').next().unwrap_or(t);
            l = format!("%%Title:{ws}{base}");
        }
        for prog in ["XCircuit v", "Rxcircuit v"] {
            while let Some(p) = l.find(prog) {
                let after = &l[p + prog.len()..];
                if !after.starts_with(|c: char| c.is_ascii_digit()) {
                    break;
                }
                let mut end = p
                    + prog.len()
                    + after
                        .find(|c: char| c.is_whitespace() || c == '"' || c == '<')
                        .unwrap_or(after.len());
                if prog == "XCircuit v" {
                    if let Some(r) = l[end..].strip_prefix(" rev ") {
                        let n = r
                            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                            .unwrap_or(r.len());
                        if n > 0 {
                            end += 5 + n;
                        }
                    }
                }
                l.replace_range(p..end, "<PROGRAM>");
            }
        }
        l = mask_svg_colors(&mask_dates(&l));
        out.push_str(&l);
        out.push_str(nl);
    }
    out
}

/// `"#` + more than 6 hex digits + `"` (C garbage) becomes `"#COLOR"`.
fn mask_svg_colors(l: &str) -> String {
    let mut out = String::new();
    let mut rest = l;
    while let Some(p) = rest.find("\"#") {
        out.push_str(&rest[..p]);
        let after = &rest[p + 2..];
        let n = after.chars().take_while(char::is_ascii_hexdigit).count();
        if n > 6 && after[n..].starts_with('"') {
            out.push_str("\"#COLOR\"");
            rest = &after[n + 1..];
        } else {
            out.push_str("\"#");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Dates in Tcl's `clock format` style ("Tue Dec 22 03:11:57 UTC 2026") become `<DATE>`.
fn mask_dates(l: &str) -> String {
    let w: Vec<&str> = l.split(' ').collect();
    let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let is_date = |i: usize| -> bool {
        w.get(i)
            .is_some_and(|d| days.iter().any(|x| d.ends_with(x)))
            && w.get(i + 3)
                .is_some_and(|t| t.len() == 8 && t.matches(':').count() == 2)
            && w.get(i + 5)
                .is_some_and(|y| y.len() >= 4 && y.chars().take(4).all(|c| c.is_ascii_digit()))
    };
    match (0..w.len()).find(|&i| is_date(i)) {
        Some(i) => {
            let first = w[i];
            let prefix = &first[..first.len() - 3];
            let last = w[i + 5];
            let suffix = &last[4..];
            let mut v: Vec<String> = w[..i].iter().map(|s| s.to_string()).collect();
            v.push(format!("{prefix}<DATE>{suffix}"));
            v.extend(w[i + 6..].iter().map(|s| s.to_string()));
            v.join(" ")
        }
        None => l.to_string(),
    }
}
