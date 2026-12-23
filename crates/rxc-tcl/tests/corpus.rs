// SPDX-License-Identifier: MIT
//! Runs the snippet corpus in tests/corpus/*.test. Expected outputs come from real
//! tclsh binaries (tests/oracle/gen.py); this test needs no tclsh at run time.

use rxc_tcl::Interp;
use std::cell::RefCell;
use std::rc::Rc;

struct Case {
    file: String,
    head: String,
    script: String,
    expect: String,
}

fn parse(file: &str, text: &str) -> Vec<Case> {
    let mut cases = Vec::new();
    let mut cur: Option<(String, Vec<String>, Vec<String>, bool)> = None;
    for line in text.split('\n') {
        if let Some(h) = line.strip_prefix("### ") {
            if let Some((head, s, e, _)) = cur.take() {
                cases.push(mk(file, head, s, e));
            }
            cur = Some((h.to_string(), vec![], vec![], false));
        } else if let Some((_, s, e, in_exp)) = cur.as_mut() {
            if line == ">>>" && !*in_exp {
                *in_exp = true;
            } else if *in_exp {
                e.push(line.to_string());
            } else {
                s.push(line.to_string());
            }
        }
    }
    if let Some((head, s, e, _)) = cur.take() {
        cases.push(mk(file, head, s, e));
    }
    cases
}

fn mk(file: &str, head: String, s: Vec<String>, mut e: Vec<String>) -> Case {
    while e.last().is_some_and(|l| l.is_empty()) {
        e.pop();
    }
    let script = format!("{}\n", s.join("\n").trim_end_matches('\n'));
    Case {
        file: file.to_string(),
        head,
        script,
        expect: e.join("\n"),
    }
}

/// Run one script the way tests/oracle/driver.tcl does.
pub fn run_case(script: &str) -> String {
    let out = Rc::new(RefCell::new(String::new()));
    let o2 = out.clone();
    let mut it = Interp::new();
    it.set_output(Box::new(move |_, t| o2.borrow_mut().push_str(t)));
    it.set_step_limit(Some(5_000_000));
    let _ = it.set_var("s", script);
    let _ = it.eval("set rc [catch {uplevel #0 $s} res]\nputs -nonewline \"rc=$rc $res\"");
    let r = out.borrow().clone();
    r
}

#[test]
fn corpus() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    // file cases create files in the working directory: use a scratch one
    let scratch = std::env::temp_dir().join(format!("rxc-tcl-corpus-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&scratch);
    let _ = std::env::set_current_dir(&scratch);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .collect();
    files.sort_by_key(|e| e.file_name());
    let mut total = 0;
    let mut skipped = 0;
    let mut failures = Vec::new();
    for f in files {
        let name = f.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".test") {
            continue;
        }
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        for c in parse(&name, &text) {
            if c.head.contains("[skip]") {
                skipped += 1;
                continue;
            }
            total += 1;
            let got = run_case(&c.script);
            if got != c.expect {
                failures.push(format!(
                    "--- {} :: {}\n{}\n  expected: {:?}\n  got:      {:?}",
                    c.file, c.head, c.script, c.expect, got
                ));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
    eprintln!(
        "corpus: {total} cases run, {skipped} skipped, {} failed",
        failures.len()
    );
    for f in failures.iter().take(60) {
        eprintln!("{f}");
    }
    assert!(
        failures.is_empty(),
        "{} of {total} corpus cases failed",
        failures.len()
    );
}
