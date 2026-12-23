// SPDX-License-Identifier: MIT
//! The real XCircuit Tcl scripts (non-GUI ones) load and run in rxc-tcl with stub
//! `xcircuit::` commands.

use rxc_tcl::Interp;
use std::cell::RefCell;
use std::rc::Rc;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn path(rel: &str) -> String {
    format!("{ROOT}/{rel}")
}

/// An interpreter whose unknown commands (xcircuit::*, Tk) are logged and return "".
fn stub_interp() -> (Interp, Rc<RefCell<String>>) {
    let out = Rc::new(RefCell::new(String::new()));
    let o2 = out.clone();
    let mut it = Interp::new();
    it.set_output(Box::new(move |_, t| o2.borrow_mut().push_str(t)));
    it.set_step_limit(Some(20_000_000));
    let r = it.eval(
        "set ::stubcalls {}\n\
         proc unknown {args} { lappend ::stubcalls [lindex $args 0]; return {} }",
    );
    assert!(r.is_ok(), "{r:?}");
    (it, out)
}

fn exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}

#[test]
fn probes_tcl_runs_with_stubs() {
    let file = path("reference/tools/probes.tcl");
    if !exists(&file) {
        return;
    }
    let (mut it, _) = stub_interp();
    let script = format!(
        r#"
        source {{{file}}}
        proc mkpoly {{}}  {{ xcircuit::polygon make 2 {{-500 -500}} {{-400 -500}} }}
        proc mklabel {{}} {{ xcircuit::label make normal {{{{Text "lbl"}}}} {{-500 -600}} }}
        proc mkinst {{}}  {{ xcircuit::instance make analog::capacitor {{-500 -700}} }}
        proc nparts {{}}  {{ xcircuit::deselect; llength [xcircuit::object parts] }}
        proc sel {{h}}    {{ xcircuit::deselect; xcircuit::select $h }}
        proc runall {{probes}} {{
            set n 0; set errs 0; set skipped 0
            foreach cmd [dict keys $probes] {{
                foreach p [dict get $probes $cmd] {{
                    lassign $p id script
                    if {{[string match skip:* $id]}} {{ incr skipped; continue }}
                    set rc [catch {{uplevel #0 $script}} res]
                    incr n
                    if {{$rc}} {{ incr errs; lappend ::errlist "$cmd/$id: $res" }}
                }}
            }}
            list $n $errs $skipped
        }}
        set ::errlist {{}}
        runall $probes
        "#
    );
    let r = it.eval(&script);
    let info = r.as_ref().err().map(|e| e.error_info()).unwrap_or_default();
    assert!(r.is_ok(), "probes.tcl failed: {info}");
    let v = r.unwrap_or_default();
    let parts: Vec<&str> = v.split(' ').collect();
    assert_eq!(parts.len(), 3, "{v}");
    let n: usize = parts[0].parse().unwrap_or(0);
    assert!(n >= 200, "only {n} probes ran");
    // with stubs returning "", only probes doing arithmetic on results may fail
    let errs = it
        .eval("join [lrange [set ::errlist] 0 20] \\n")
        .unwrap_or_default();
    let nerr: usize = parts[1].parse().unwrap_or(0);
    assert!(nerr <= n / 4, "{nerr} probes failed:\n{errs}");
}

#[test]
fn run_probe_normalize_works() {
    // the normalize helper of run_probe.tcl: regexp -all -inline, dict, string map
    let (mut it, _) = stub_interp();
    let r = it.eval(
        r#"
        namespace eval ::rxcprobe {}
        set ::rxcprobe::work /tmp/w
        proc ::rxcprobe::normalize {s} {
            set s [string map [list $::rxcprobe::work <WORK>] $s]
            set map {}
            set n 0
            foreach h [regexp -all -inline {\mH[0-9A-Fa-f]{6,}\M} $s] {
                if {![dict exists $map $h]} { dict set map $h "<h[incr n]>" }
            }
            return [string map $map $s]
        }
        ::rxcprobe::normalize "H0A1B2C3 and H0A1B2C3 and HFFFFFF00 in /tmp/w/x"
        "#,
    );
    assert_eq!(
        r.ok().as_deref(),
        Some("<h1> and <h1> and <h2> in <WORK>/x")
    );
}

fn source_with_stubs(rel: &str, after: &str) -> (String, Interp) {
    let file = path(rel);
    let (mut it, out) = stub_interp();
    let r = it.eval(&format!(
        "namespace eval xcircuit {{}}\nsource {{{file}}}\n{after}"
    ));
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            let msg = format!("{rel}: {}\noutput: {}", e.error_info(), out.borrow());
            assert!(msg.is_empty(), "{msg}");
            String::new()
        }
    };
    (v, it)
}

#[test]
fn sinusoid_tcl() {
    if !exists(&path("runtime/lib/sinusoid.tcl")) {
        return;
    }
    // sinusoid calls "polygon make N {x y} ..." through eval: capture its arguments
    let (v, _) = source_with_stubs(
        "runtime/lib/sinusoid.tcl",
        "proc polygon {args} { set ::poly $args; return H0001 }\nproc refresh {} {}\n\
         list [sinusoid 100 500] [lrange $::poly 0 4] [llength $::poly]",
    );
    assert_eq!(v, "H0001 {make 50 {0 0} {10 12} {20 24}} 52");
}

#[test]
fn keybindings_default_tcl() {
    if !exists(&path("runtime/lib/keybindings_default.tcl")) {
        return;
    }
    let (v, _) = source_with_stubs("runtime/lib/keybindings_default.tcl", "");
    let _ = v;
}

#[test]
fn matgen_pcbout_synopsys_define_procs() {
    for (rel, procs) in [
        ("runtime/lib/matgen.tcl", "matgen dec2rgb"),
        ("runtime/lib/pcbout.tcl", "xcirc_to_pcb string_to_text"),
        (
            "runtime/lib/synopsys.tcl",
            "read_synopsys scaleval parse_arg",
        ),
    ] {
        if !exists(&path(rel)) {
            continue;
        }
        let (v, _) = source_with_stubs(
            rel,
            &format!("set r {{}}; foreach p {{{procs}}} {{ lappend r [llength [info procs $p]] }}; set r"),
        );
        assert!(!v.contains('0'), "{rel}: procs missing: {v}");
    }
}

#[test]
fn synopsys_helpers_compute() {
    if !exists(&path("runtime/lib/synopsys.tcl")) {
        return;
    }
    let (v, _) = source_with_stubs(
        "runtime/lib/synopsys.tcl",
        "list [scaleval 10] [rotinvert 90]",
    );
    assert!(!v.is_empty());
}

#[test]
fn xcircuit_tcl_startup_with_stubs() {
    if !exists(&path("runtime/lib/xcircuit.tcl")) {
        return;
    }
    let dir = path("runtime/lib");
    let (mut it, out) = stub_interp();
    let r = it.eval(&format!(
        "set ::env(XCIRCUIT_SRC_DIR) {{{dir}}}\nset ::env(XCIRCUIT_LIB_DIR) {{{dir}}}\n\
         set ::argv {{-nowrapper}}; set ::argc 1; set ::batch_mode true\n\
         package provide Xcircuit 3.10\n\
         source {{{dir}/xcircuit.tcl}}\nset XCIRCUIT_SRC_DIR"
    ));
    match r {
        Ok(v) => assert!(v.ends_with("runtime/lib"), "{v}"),
        Err(e) => {
            let msg = format!("xcircuit.tcl: {}\n{}", e.error_info(), out.borrow());
            assert!(msg.is_empty(), "{msg}");
        }
    }
}

#[test]
fn make_cases_tcl_runs_with_stubs() {
    let file = path("reference/tools/make_cases.tcl");
    let lib = path("runtime/lib");
    if !exists(&file) || !exists(&lib) {
        return;
    }
    let out = std::env::temp_dir().join(format!("rxc-tcl-mkcases-{}", std::process::id()));
    let outs = out.display().to_string();
    for case in [
        "elements",
        "text",
        "params",
        "globals",
        "hier",
        "bus",
        "multipage",
        "pagesetup",
    ] {
        let (mut it, _) = stub_interp();
        let r = it.eval(&format!(
            "rename cd {{}}; proc cd {{args}} {{}}\n\
             package provide Xcircuit 3.10\n\
             set argv [list {{{lib}}} {case} {{{outs}}}]; set argc 3\n\
             source {{{file}}}"
        ));
        assert!(
            matches!(r, Err(rxc_tcl::TclError::Exit(0))),
            "{case}: {r:?}"
        );
        let steps =
            std::fs::read_to_string(out.join(format!("case_{case}.steps.tsv"))).unwrap_or_default();
        assert!(steps.starts_with("start\tok\t3.10"), "{case}: {steps}");
        assert!(steps.lines().count() > 3, "{case}: {steps}");
    }
    let _ = std::fs::remove_dir_all(&out);
}
