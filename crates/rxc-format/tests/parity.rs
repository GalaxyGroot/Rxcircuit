// SPDX-License-Identifier: MIT
//! P2-1/P2-2 acceptance: every corpus file loads, and re-saving it gives the C XCircuit's
//! `roundtrip.ps` / `roundtrip.lps` from reference/expected, after refcheck.py's masks.
//!
//! Colors are compared too: the reference was regenerated with the batch-mode color fix
//! (CHANGELOG). Expression parameters are evaluated with rxc-tcl.

use rxc_format::{reader, writer, Env};
use rxc_model::params::{ExprEval, TCL_ERROR, TCL_OK};
use rxc_model::Doc;
use std::path::{Path, PathBuf};

/// Expression parameters through rxc-tcl, with `netlist get` before any netlist exists
/// giving "No netlist." as in the C program.
struct TclEval(rxc_tcl::Interp);
impl TclEval {
    fn new() -> TclEval {
        let mut i = rxc_tcl::Interp::new();
        i.register_fn("netlist", |_i, _a| {
            Err(rxc_tcl::TclError::msg("No netlist."))
        });
        TclEval(i)
    }
}
impl ExprEval for TclEval {
    fn eval(&mut self, s: &str) -> (i32, String) {
        match self.0.eval_global(s) {
            Ok(r) => (TCL_OK, r),
            Err(e) => (TCL_ERROR, e.message()),
        }
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn normalize(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data);
    let mut out = Vec::new();
    for line in text.split('\n') {
        let mut l = line.trim_end_matches('\r').to_string();
        if l.starts_with("%%CreationDate:") {
            l = "%%CreationDate: <DATE>".into();
        }
        if let Some(rest) = l.strip_prefix("%%Title:") {
            let base = rest.trim().rsplit('/').next().unwrap_or("").to_string();
            l = format!("%%Title: {base}");
        }
        if let Some(p) = l.find("XCircuit v") {
            let end = l[p..].find(['\n']).map(|e| p + e).unwrap_or(l.len());
            l.replace_range(p..end, "<PROGRAM>");
        }
        // dates from clock format
        for day in ["Mon ", "Tue ", "Wed ", "Thu ", "Fri ", "Sat ", "Sun "] {
            while let Some(p) = l.find(&format!("({day}")) {
                let Some(e) = l[p..].find(')') else { break };
                l.replace_range(p..p + e + 1, "(<DATE>)");
            }
        }
        out.push(l);
    }
    out
}

fn first_diff(a: &[String], b: &[String]) -> Option<(usize, String, String)> {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x != y {
            return Some((i + 1, x.clone(), y.clone()));
        }
    }
    if a.len() != b.len() {
        return Some((
            a.len().min(b.len()) + 1,
            format!("{} lines", a.len()),
            format!("{} lines", b.len()),
        ));
    }
    None
}

#[test]
fn roundtrip_matches_c_reference() {
    let env = Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    let mut base = Doc::new();
    rxc_format::fonts::startup(&mut base, &env);
    let (mut same, mut diff) = (0, Vec::new());
    for group in ["examples", "cases", "libraries"] {
        let dir = root().join("reference/corpus").join(group);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let key = format!("{group}/{name}");
            let exp_dir = root().join("reference/expected").join(group).join(&name);
            let lib = name.ends_with(".lps");
            let exp = exp_dir.join(if lib { "roundtrip.lps" } else { "roundtrip.ps" });
            let Ok(expected) = std::fs::read(&exp) else {
                continue;
            };
            let mut doc = base.clone();
            let mut ev = TclEval::new();
            let got = if lib {
                let ul = reader::LIBRARY + doc.userlib() as i32;
                reader::library_load_command(&mut doc, &env, &mut ev, &f.to_string_lossy(), ul);
                let tech = doc
                    .technologies
                    .iter()
                    .find(|t| {
                        t.filename
                            .as_deref()
                            .map(Path::new)
                            .and_then(|p| p.file_stem())
                            == f.file_stem()
                    })
                    .map(|t| t.technology.clone());
                writer::savetechnology_bytes(
                    &mut doc,
                    &mut ev,
                    tech.as_deref().filter(|t| !t.is_empty()),
                )
            } else {
                reader::loadfile(&mut doc, &env, &mut ev, &f.to_string_lossy()).expect("load");
                writer::savefile_bytes(&mut doc, &env, &mut ev).expect("save")
            };
            match first_diff(&normalize(&expected), &normalize(&got)) {
                None => same += 1,
                Some((line, r, c)) => {
                    diff.push(format!("{key}:{line}\n   ref:  {r}\n   cand: {c}"))
                }
            }
        }
    }
    eprintln!("round trip: {same} identical, {} different", diff.len());
    assert!(
        diff.is_empty(),
        "round-trip differences:\n{}",
        diff.join("\n")
    );
    assert!(same >= 40, "too few files compared: {same}");
}
