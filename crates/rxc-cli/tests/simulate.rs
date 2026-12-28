// SPDX-License-Identifier: MIT
//! `rxcircuit simulate` and the commands `simulate`, `simplot`, `waves` with a stand-in
//! for rsvsim: a script that prints its arguments and writes the raw file.

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod common;
use common::{code, root, scratch};

const BIN: &str = env!("CARGO_BIN_EXE_rxcircuit");

/// The stand-in, in `dir`.
fn stand_in(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        let p = dir.join("fake.bat");
        let text = "@echo off\r\necho got %*\r\nif not \"%4\"==\"\" echo raw> %4\r\n";
        std::fs::write(&p, text).unwrap();
        return p;
    }
    let p = dir.join("fake.sh");
    std::fs::write(
        &p,
        "#!/bin/sh\necho \"got $*\"\n[ -z \"$4\" ] || echo raw > \"$4\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    p
}

/// Run rxcircuit in `dir`, which is also the home folder.
fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("USERPROFILE", dir)
        .env_remove("RSVSIM")
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn a_test_circuit_gets_a_fresh_netlist_beside_it() {
    let d = scratch("simulate-test");
    let fake = stand_in(&d);
    std::fs::write(
        d.join(".rxcircuitrc"),
        format!("toolbar left\nsimulator {}\n", fake.display()),
    )
    .unwrap();
    std::fs::copy(
        root().join("reference/corpus/examples/analog1.ps"),
        d.join("analog1.ps"),
    )
    .unwrap();
    let tb = d.join("tests");
    std::fs::create_dir_all(&tb).unwrap();
    std::fs::write(
        tb.join("tb.cir"),
        "t\n.include analog1.spc\n.tran 1n 1u\n.end\n",
    )
    .unwrap();
    let o = run_in(&d, &["simulate", "analog1.ps", "tests/tb.cir", "--ascii"]);
    let t = text(&o);
    assert_eq!(code(&o), 0, "{t}");
    assert!(t.contains("got spice tb.cir --raw tb.raw --ascii"), "{t}");
    assert!(t.contains("Simulation done") && !t.contains("Note:"), "{t}");
    let net = std::fs::read_to_string(tb.join("analog1.spc")).unwrap();
    assert!(net.contains("M1 int2 int2 GND GND nmos"), "{net}");
    // the test circuit ends the deck, not the netlist it includes
    assert!(!net.contains(".end"), "{net}");
    assert!(tb.join("tb.raw").is_file());

    // a file of the user's with the netlist's name stays
    std::fs::write(tb.join("analog1.spc"), "* mine\n").unwrap();
    let o = run_in(&d, &["simulate", "analog1.ps", "tests/tb.cir"]);
    assert_eq!(code(&o), 1);
    assert!(text(&o).contains("not replaced"), "{}", text(&o));
}

#[test]
fn a_drawing_alone_needs_an_analysis() {
    let d = scratch("simulate-alone");
    let fake = stand_in(&d);
    std::fs::write(
        d.join(".rxcircuitrc"),
        format!("simulator {}\n", fake.display()),
    )
    .unwrap();
    std::fs::copy(
        root().join("reference/corpus/examples/analog1.ps"),
        d.join("analog1.ps"),
    )
    .unwrap();
    let o = run_in(&d, &["simulate", "analog1.ps"]);
    assert_eq!(code(&o), 1);
    assert!(text(&o).contains("no analysis"), "{}", text(&o));
    assert!(!d.join("analog1.spc").exists());
    // a tutorial has its analysis in the drawing
    let o = run_in(
        &d,
        &[
            "eval",
            "source [file join $XCIRCUIT_LIB_DIR tutorials inverter.tcl]; simulate; \
             simplot v(in) v(out) -o a.svg; simlog",
        ],
    );
    let t = text(&o);
    assert_eq!(code(&o), 0, "{t}");
    assert!(
        t.contains("got spice inverter.spc --raw inverter.raw"),
        "{t}"
    );
    assert!(t.contains("got plot --file"), "{t}");
    assert!(std::fs::read_to_string(d.join("inverter.spc"))
        .unwrap()
        .contains(".end"));
}

#[test]
fn failures_are_reported() {
    let d = scratch("simulate-fail");
    let o = run_in(&d, &["simulate"]);
    assert_eq!(code(&o), 2);
    let o = run_in(&d, &["simulate", "gone.ps"]);
    assert_eq!(code(&o), 1);
    // rxcircuit itself as the simulator: it knows no `spice`
    std::fs::write(d.join(".rxcircuitrc"), format!("simulator {}\n", BIN)).unwrap();
    let o = run_in(&d, &["eval", "rsvsim spice x.cir"]);
    assert_eq!(code(&o), 1);
    assert!(
        text(&o).contains("rsvsim failed: exit status 2"),
        "{}",
        text(&o)
    );
}

#[test]
fn number_checks_numbers_and_saves() {
    let d = scratch("number");
    let draw = "source [file join $XCIRCUIT_LIB_DIR tutorials nor2.tcl]; \
                netlist autonumber -forget; page filename nor2; page save nor2";
    assert_eq!(code(&run_in(&d, &["eval", draw])), 0);
    let before = std::fs::read(d.join("nor2.ps")).unwrap();
    let o = run_in(&d, &["number", "nor2.ps", "--check"]);
    assert_eq!(code(&o), 1);
    assert!(
        text(&o).contains("Without a number: 4 of 4"),
        "{}",
        text(&o)
    );
    let o = run_in(&d, &["number", "nor2.ps", "-o", "new.ps"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(std::fs::read(d.join("nor2.ps")).unwrap(), before);
    let o = run_in(&d, &["number", "new.ps", "--check"]);
    assert_eq!(code(&o), 0, "{}", text(&o));
    // the PMOS are above: they come first
    let o = run_in(&d, &["netlist", "new.ps", "spice", "-"]);
    let t = text(&o);
    assert!(
        t.contains("M1 int4 A Vdd Vdd pfet") || t.contains("Vdd Vdd pfet"),
        "{t}"
    );
    assert!(
        t.lines()
            .any(|l| l.starts_with("M1 ") && l.contains("pfet")),
        "{t}"
    );
    assert!(
        t.lines()
            .any(|l| l.starts_with("M4 ") && l.contains("nfet")),
        "{t}"
    );
    // the file itself; the second time there is nothing to do
    assert_eq!(code(&run_in(&d, &["number", "nor2.ps"])), 0);
    let o = run_in(&d, &["number", "nor2.ps", "--renumber"]);
    assert!(text(&o).contains("Nothing to number"), "{}", text(&o));
    assert_eq!(
        code(&run_in(&d, &["number", "nor2.ps", "--check", "--renumber"])),
        2
    );
}
