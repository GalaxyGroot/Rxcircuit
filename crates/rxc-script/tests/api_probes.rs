// SPDX-License-Identifier: MIT
//! P6-2 acceptance: the P0-6 API probes (`reference/tools/probes.tcl`) run against the
//! Rust engine exactly as `reference/tools/run_probe.tcl` runs them against the C
//! XCircuit (one fresh engine and interpreter per command, fixture
//! `reference/corpus/cases/case_hier.ps` loaded, same helper procs and normalization),
//! compared with `reference/expected/api/<command>.tsv`.
//!
//! Prints the pass count per command and every difference. Set `RXC_PROBE_CMD` to run
//! a single command.

// run_all runs on its own thread, outside the #[test] function.
#![allow(clippy::unwrap_used)]

use rxc_engine::Env;
use rxc_script::probes::run_command;
use std::path::PathBuf;

/// Minimum number of matching probes, counting [`INTENTIONAL`] ones (raise as the port
/// improves).
const MIN_PASS: usize = 226;

/// Probes where Rxcircuit differs from XCircuit on purpose (decisions in docs/plan.md):
/// (command, expected line, the line Rxcircuit gives, reason).
const INTENTIONAL: &[(&str, &str, &str, &str)] = &[(
    "undo",
    "0\tafter_make\tok\t1",
    "0\tafter_make\tok\t0",
    "D6: every change is undoable; XCircuit records no undo step for `polygon make`",
)];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn api_probes() {
    let h = std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(run_all);
    let r = h.map(|t| t.join());
    assert!(matches!(r, Ok(Ok(()))), "probe run failed: {r:?}");
}

fn run_all() {
    let expected_dir = root().join("reference/expected/api");
    let probes = root()
        .join("reference/tools/probes.tcl")
        .to_string_lossy()
        .into_owned();
    let fixture_src = root().join("reference/corpus/cases/case_hier.ps");
    let work = std::env::temp_dir().join(format!("rxc_probes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    std::env::set_current_dir(&work).unwrap();
    let fixture = work.join("fixture.ps");
    let only = std::env::var("RXC_PROBE_CMD").ok();

    let mut names: Vec<String> = std::fs::read_dir(&expected_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".tsv"))
                .map(str::to_string)
        })
        .collect();
    names.sort();
    let (mut total, mut passed, mut intentional) = (0usize, 0usize, 0usize);
    let mut report = String::new();
    for cmd in &names {
        if only.as_deref().is_some_and(|o| o != cmd) {
            continue;
        }
        std::fs::copy(&fixture_src, &fixture).unwrap();
        let exp = std::fs::read_to_string(expected_dir.join(format!("{cmd}.tsv"))).unwrap();
        let exp: Vec<&str> = exp.lines().collect();
        let env = Env {
            lib_dirs: vec![root().join("runtime/lib")],
        };
        let got = run_command(
            env,
            cmd,
            &work.to_string_lossy(),
            &fixture.to_string_lossy(),
            &probes,
        )
        .unwrap_or_else(|e| vec![format!("-\tstart\terror\t{e}")]);
        let mut ok = 0;
        for (i, e) in exp.iter().enumerate() {
            let g = got.get(i).map(String::as_str).unwrap_or("<missing>");
            if g == *e {
                ok += 1;
            } else if let Some((.., why)) = INTENTIONAL
                .iter()
                .find(|(c, x, r, _)| c == cmd && x == e && *r == g)
            {
                ok += 1;
                intentional += 1;
                report.push_str(&format!("  {cmd}: intentional difference [{g}]: {why}\n"));
            } else {
                report.push_str(&format!(
                    "  {cmd}: expected [{e}]\n  {cmd}:      got [{g}]\n"
                ));
            }
        }
        total += exp.len();
        passed += ok;
        println!("{cmd:15} {ok}/{}", exp.len());
    }
    println!("{report}");
    println!("TOTAL {passed}/{total} ({intentional} intentional differences)");
    let _ = std::env::set_current_dir(std::env::temp_dir());
    if only.is_none() {
        assert!(passed >= MIN_PASS, "only {passed}/{total} probes match");
    }
}
