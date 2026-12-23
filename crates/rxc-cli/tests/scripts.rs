// SPDX-License-Identifier: MIT
//! P6-3 acceptance: XCircuit's non-GUI scripts run under Rxcircuit as under the C
//! XCircuit. `reference/tools/gen_scripts.tcl` is the oracle script: it sources the C
//! distribution's `xcircuit.tcl` with `-nowrapper` (batch mode) and runs one case
//! (sinusoid.tcl, the default key bindings, an `.xcircuitrc`, pcbout.tcl), writing
//! steps.tsv and the files the case produces.
//!
//! Each case runs as `rxcircuit run gen_scripts.tcl <lib> <case> <out>`. When the C
//! reference `reference/expected/scripts/<case>/` exists (run_scripts.sh in Docker), the
//! steps and produced files must match it, with the Docker paths (`/out/scripts/<case>`,
//! `/opt/xcircuit`, `/ref`) mapped. Until then every step must succeed, except the ones
//! in [`LEGIT_ERRORS`], which fail in the C program too.

// Test helpers outside #[test] functions unwrap too.
#![allow(clippy::unwrap_used)]

mod common;
use common::{bin, normalize, plain, root};
use std::path::{Path, PathBuf};

const CASES: [&str; 4] = ["sinusoid", "keybindings", "xcircuitrc_music", "pcbout"];

/// Steps that fail under the C XCircuit as well: (case, step, result prefix, reason).
const LEGIT_ERRORS: &[(&str, &str, &str, &str)] = &[
    (
        "xcircuitrc_music",
        "source",
        "invalid command name \"xcircuit::xschema\"",
        "the Tcl XCircuit has no xschema command (only the old rc-file and Python \
         front ends know it), so sourcing the example rc file stops there",
    ),
    (
        "pcbout",
        "source",
        "invalid command name \".xcircuit.menubar.netlistbutton.netlistmenu\"",
        "pcbout.tcl ends by adding a Tk menu entry; batch mode has no window",
    ),
    (
        "pcbout",
        "convert",
        "couldn't execute \"/usr/local/share/pcb//QueryLibrary.sh\"",
        "xcirc_to_pcb runs PCB's QueryLibrary.sh for every part; PCB is not installed",
    ),
];

/// Lines that differ from the C XCircuit by a decision in docs/plan.md:
/// (case, file, C line, our line).
const DECIDED: &[(&str, &str, &str, &str)] = &[(
    // Pan is bound to p only, not the arrow keys
    "keybindings",
    "steps.tsv",
    "func:Pan\tok\tDown, Up, Right, Left, p",
    "func:Pan\tok\tp",
)];

/// Accepted while `netlist make` is missing from rxc-script (P6-2): (case, step, result).
const PENDING: &[(&str, &str, &str)] = &[(
    "pcbout",
    "convert",
    "netlist: not supported in this version",
)];

fn lib_dir() -> PathBuf {
    plain(root().join("runtime/lib").canonicalize().unwrap())
}

struct Run {
    out: PathBuf,
    steps: Vec<(String, String, String)>,
    status: i32,
    log: String,
}

fn run_case(case: &str) -> Run {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rxc_scripts");
    let out = base.join(case);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let out = plain(out.canonicalize().unwrap());
    let script = root().join("reference/tools/gen_scripts.tcl");
    // the scratch directory as working directory: no stray .xcircuitrc is read
    let o = bin()
        .current_dir(&base)
        .arg("run")
        .arg(&script)
        .arg(lib_dir())
        .arg(case)
        .arg(&out)
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let text = std::fs::read_to_string(out.join("steps.tsv")).unwrap_or_default();
    let steps = text
        .lines()
        .map(|l| {
            let mut f = l.splitn(3, '\t');
            let a = f.next().unwrap_or("").to_string();
            let b = f.next().unwrap_or("").to_string();
            let c = f.next().unwrap_or("").to_string();
            (a, b, c)
        })
        .collect();
    Run {
        out,
        steps,
        status: o.status.code().unwrap_or(-1),
        log,
    }
}

/// Our paths as the Docker run recorded them (run_scripts.sh: lib /opt/xcircuit, out
/// /out/scripts/<case>, the reference tree /ref).
fn docker_paths(s: &str, out: &Path, case: &str) -> String {
    let mut t = s.replace(&*out.to_string_lossy(), &format!("/out/scripts/{case}"));
    t = t.replace(&*lib_dir().to_string_lossy(), "/opt/xcircuit");
    if let Ok(r) = root().join("reference").canonicalize().map(plain) {
        t = t.replace(&*r.to_string_lossy(), "/ref");
    }
    t
}

fn compare_with_reference(case: &str, r: &Run, exp: &Path) -> Vec<String> {
    let mut diffs = Vec::new();
    let mut files: Vec<String> = std::fs::read_dir(exp)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| !f.starts_with('.') && f != "log.txt" && f != "exit.txt")
        .collect();
    files.sort();
    for f in files {
        let want = std::fs::read(exp.join(&f)).unwrap();
        let Ok(got) = std::fs::read(r.out.join(&f)) else {
            diffs.push(format!("{case}/{f}: not produced"));
            continue;
        };
        let got = docker_paths(&String::from_utf8_lossy(&got), &r.out, case);
        let (g, w) = (normalize(got.as_bytes()), normalize(&want));
        if g != w {
            for (i, (a, b)) in g.lines().zip(w.lines()).enumerate() {
                let decided = DECIDED.contains(&(case, f.as_str(), b, a));
                if a != b && !decided {
                    diffs.push(format!(
                        "{case}/{f}:{}\n    C:    {b}\n    Rust: {a}",
                        i + 1
                    ));
                    break;
                }
            }
            if g.lines().count() != w.lines().count() {
                diffs.push(format!(
                    "{case}/{f}: {} lines, C has {}",
                    g.lines().count(),
                    w.lines().count()
                ));
            }
        }
    }
    diffs
}

fn check_without_reference(case: &str, r: &Run) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, status, result) in &r.steps {
        if status == "ok" {
            continue;
        }
        if let Some(l) = LEGIT_ERRORS
            .iter()
            .find(|l| l.0 == case && l.1 == name && result.starts_with(l.2))
        {
            eprintln!("  {case}/{name}: error as in C ({})", l.3);
        } else if PENDING
            .iter()
            .any(|p| p.0 == case && p.1 == name && result == p.2)
        {
            eprintln!("  {case}/{name}: error pending P6-2 ({result})");
        } else {
            problems.push(format!("{case}/{name}: {status} {result}"));
        }
    }
    problems
}

#[test]
fn gen_scripts_cases() {
    let mut problems = Vec::new();
    for case in CASES {
        let r = run_case(case);
        eprintln!(
            "case {case}: exit {}, {} steps, {} errors",
            r.status,
            r.steps.len(),
            r.steps.iter().filter(|s| s.1 != "ok").count()
        );
        if r.status != 0 {
            problems.push(format!("{case}: exit status {}\n{}", r.status, r.log));
        }
        match r.steps.first() {
            Some((n, s, v)) if n == "start" && s == "ok" && v == "3.10" => {}
            other => problems.push(format!("{case}: bad start step {other:?}\n{}", r.log)),
        }
        if case == "sinusoid" {
            let ps = std::fs::read(r.out.join("sinusoid.ps")).unwrap_or_default();
            if !ps.starts_with(b"%!PS-Adobe-3.0") {
                problems.push("sinusoid.ps not written".into());
            }
        }
        let exp = root().join("reference/expected/scripts").join(case);
        if exp.join("steps.tsv").is_file() {
            problems.extend(compare_with_reference(case, &r, &exp));
        } else {
            eprintln!("  note: the C reference {} is pending (reference/rebuild_all.sh); checking that every step runs", exp.display());
            problems.extend(check_without_reference(case, &r));
            // what the cases must produce in any case
            let want: &[(&str, &str)] = match case {
                "sinusoid" => &[("draw", "1"), ("save", "1")],
                "pcbout" => &[("load", ""), ("exists", "1")],
                "xcircuitrc_music" => &[
                    ("boxedit", "rhomboidy"),
                    ("colorscheme", "inverse"),
                    ("label_family", "Times-Roman"),
                ],
                "keybindings" => &[("key:r", "Rotate"), ("func:Copy", "c")],
                _ => &[],
            };
            for (step, value) in want {
                if !r.steps.iter().any(|s| s.0 == *step && s.2 == *value) {
                    problems.push(format!("{case}/{step}: expected \"{value}\""));
                }
            }
            let expected_steps = match case {
                "sinusoid" => 4,
                "keybindings" => 25,
                "xcircuitrc_music" => 8,
                "pcbout" => 5,
                _ => 0,
            };
            if r.steps.len() != expected_steps {
                problems.push(format!(
                    "{case}: {} steps, expected {expected_steps}",
                    r.steps.len()
                ));
            }
        }
    }
    for p in &problems {
        eprintln!("PROBLEM {p}");
    }
    assert!(problems.is_empty(), "{} problems", problems.len());
}
