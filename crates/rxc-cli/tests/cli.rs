// SPDX-License-Identifier: MIT
//! P7-2 acceptance: the `rxcircuit` binary's batch commands (convert, svg, png, pdf,
//! netlist, run, eval), run as a separate process on the reference corpus and compared
//! with `reference/expected/` after the normalization `reference/tools/refcheck.py`
//! applies.

// Test helpers outside #[test] functions unwrap too.
#![allow(clippy::unwrap_used)]

use std::path::Path;

mod common;
use common::{bin, code, normalize, root, run, scratch};

const COMMANDS: [&str; 16] = [
    "info",
    "save",
    "convert",
    "svg",
    "png",
    "pdf",
    "netlist",
    "number",
    "simulate",
    "run",
    "eval",
    "mcp",
    "gui",
    "reference",
    "help",
    "version",
];

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The overview: what the program is, how to start, where to learn more.
#[test]
fn help_overview() {
    let o = run(&["help"]);
    let s = text(&o.stdout);
    assert_eq!(code(&o), 0);
    assert!(o.stderr.is_empty());
    assert!(
        s.starts_with(&format!("rxcircuit {} - ", env!("CARGO_PKG_VERSION"))),
        "{s}"
    );
    for part in [
        "usage: rxcircuit <command>",
        "Examples:",
        "XCIRCUIT_LIB_DIR",
        "Exit status:",
        "rxcircuit help <command>",
        "github.com/GalaxyGroot/Rxcircuit",
    ] {
        assert!(s.contains(part), "no {part}: {s}");
    }
    for line in s.lines() {
        assert!(line.len() <= 80, "too wide: {line}");
    }
    for flag in ["-h", "--help"] {
        assert_eq!(run(&[flag]).stdout, o.stdout, "{flag}");
    }
}

/// `help <command>`, `<command> --help` and `<command> -h` give that command's page.
#[test]
fn help_per_command() {
    for cmd in COMMANDS {
        let o = run(&["help", cmd]);
        let s = text(&o.stdout);
        assert_eq!(code(&o), 0, "{cmd}: {}", text(&o.stderr));
        assert!(s.starts_with(&format!("rxcircuit {cmd} - ")), "{cmd}: {s}");
        assert!(
            s.contains("usage: rxcircuit ") && s.contains("Examples:"),
            "{s}"
        );
        for line in s.lines() {
            assert!(line.len() <= 80, "{cmd}, too wide: {line}");
        }
        if cmd != "version" && cmd != "help" {
            for flag in ["--help", "-h"] {
                let f = run(&[cmd, flag]);
                assert_eq!((code(&f), text(&f.stdout)), (0, s.clone()), "{cmd} {flag}");
            }
        }
    }
    // the flag wins over the other arguments
    let o = run(&["netlist", "no-such.ps", "spice", "--help"]);
    assert_eq!(code(&o), 0);
    // a script's own --help reaches the script
    let o = run(&["eval", "--help"]);
    assert!(text(&o.stdout).starts_with("rxcircuit eval - "));
    let d = scratch("help-argv");
    let t = d.join("a.tcl");
    std::fs::write(&t, "puts $::argv\n").unwrap();
    let o = run(&["run", t.to_str().unwrap(), "--help"]);
    assert_eq!(text(&o.stdout).trim(), "--help");
}

/// Wrong input says what was wrong, suggests the command and points to its help.
#[test]
fn help_on_mistakes() {
    for args in [&["netlst", "x"][..], &["help", "netlst"]] {
        let o = run(args);
        let e = text(&o.stderr);
        assert_eq!(code(&o), 2);
        assert!(
            e.starts_with("rxcircuit: unknown command \"netlst\""),
            "{e}"
        );
        assert!(e.contains("Did you mean \"netlist\"?"), "{e}");
        assert!(e.lines().count() <= 4, "{e}");
    }
    let e = text(&run(&["frobnicate"]).stderr);
    assert!(!e.contains("Did you mean"), "{e}");
    let e = text(&run(&["missing.ps"]).stderr);
    assert!(
        e.starts_with("rxcircuit: no such file \"missing.ps\""),
        "{e}"
    );
    for (args, cmd) in [
        (&["info"][..], "info"),
        (&["eval"], "eval"),
        (&["png", "a.ps", "b.png", "--bogus"], "png"),
        (&["gui", "--bogus"], "gui"),
    ] {
        let o = run(args);
        let e = text(&o.stderr);
        assert_eq!(code(&o), 2, "{args:?}");
        assert!(e.contains(&format!("rxcircuit help {cmd}")), "{e}");
    }
}

#[test]
fn usage_and_exit_codes() {
    let o = run(&[]);
    assert_eq!(code(&o), 2);
    assert!(String::from_utf8_lossy(&o.stderr).contains("usage: rxcircuit"));
    let o = run(&["help"]);
    assert_eq!(code(&o), 0);
    for cmd in ["convert", "svg", "png", "netlist", "run", "eval"] {
        assert!(
            String::from_utf8_lossy(&o.stdout).contains(&format!("  {cmd} ")),
            "usage lacks {cmd}"
        );
    }
    let d = scratch("usage");
    let out = d.join("x.svg");
    let out = out.to_str().unwrap();
    let analog1 = root().join("reference/corpus/examples/analog1.ps");
    let analog1 = analog1.to_str().unwrap();
    assert_eq!(code(&run(&["bogus"])), 2);
    assert_eq!(code(&run(&["convert", analog1])), 2);
    assert_eq!(code(&run(&["convert", analog1, "x.unknown"])), 2);
    assert_eq!(code(&run(&["png", analog1, out, "--size", "0x0"])), 2);
    assert_eq!(code(&run(&["png", analog1, out, "--dpi", "inf"])), 2);
    assert_eq!(code(&run(&["svg", analog1, out, "0"])), 2);
    assert_eq!(code(&run(&["netlist", analog1, "verilog"])), 2);
    assert_eq!(code(&run(&["eval"])), 2);
    // failures
    assert_eq!(code(&run(&["svg", "/nonexistent/file.ps", out])), 1);
    assert_eq!(code(&run(&["svg", analog1, out, "7"])), 1);
    assert_eq!(
        code(&run(&["convert", analog1, "/nonexistent/dir/x.svg"])),
        1
    );
    assert!(!Path::new(out).exists());
}

/// Every reference example, laid out as the reference run had it (input copied to
/// `<out>/examples/<file>/.input/<file>`, `<out>` recorded as `/out`): `svg` gives
/// page.svg, `convert` to .ps the round-trip save, `netlist all` the five netlists, all
/// equal after normalization.
#[test]
fn svg_netlist_convert_match_reference() {
    let d = scratch("ref");
    let exp = root().join("reference/expected/examples");
    let corpus = root().join("reference/corpus/examples");
    let mut names: Vec<String> = std::fs::read_dir(&exp)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let dstr = d.to_string_lossy().into_owned();
    let mut checked = 0;
    let mut diffs = Vec::new();
    for name in &names {
        let src = corpus.join(name);
        let edir = exp.join(name);
        if !src.is_file() || !edir.join("page.svg").is_file() {
            continue;
        }
        let odir = d.join("examples").join(name);
        std::fs::create_dir_all(odir.join(".input")).unwrap();
        let input = odir.join(".input").join(name);
        std::fs::copy(&src, &input).unwrap();
        let input = input.to_string_lossy().into_owned();
        let mut step = |what: &str, args: Vec<String>| -> bool {
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            let o = run(&a);
            if code(&o) != 0 {
                diffs.push(format!(
                    "{name} {what}: exit {} {}",
                    code(&o),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
            code(&o) == 0
        };
        let svg = odir.join("page.svg").to_string_lossy().into_owned();
        step("svg", vec!["svg".into(), input.clone(), svg]);
        let ps = odir.join("roundtrip.ps").to_string_lossy().into_owned();
        step("convert .ps", vec!["convert".into(), input.clone(), ps]);
        let nd = odir.to_string_lossy().into_owned();
        let steps = std::fs::read_to_string(edir.join("steps.tsv")).unwrap_or_default();
        if steps.contains("netlist_spice\tok") {
            step(
                "netlist all",
                vec!["netlist".into(), input.clone(), "all".into(), nd],
            );
        }
        let mut files: Vec<String> = std::fs::read_dir(&edir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| {
                f == "page.svg"
                    || f == "roundtrip.ps"
                    || [".spice", ".spiceflat", ".sim", ".simflat", ".pcb"]
                        .iter()
                        .any(|x| f.ends_with(x))
            })
            .collect();
        files.sort();
        for f in files {
            // netlists of the other pages (the reference wrote every page's)
            if f != "page.svg" && f != "roundtrip.ps" && !odir.join(&f).is_file() {
                continue;
            }
            checked += 1;
            let got = std::fs::read(odir.join(&f)).unwrap_or_default();
            let mut got = String::from_utf8_lossy(&got).replace(&dstr, "/out");
            if cfg!(windows) {
                // the rest of the recorded path, as the reference has it
                got = got.replace("\\examples\\", "/examples/");
                got = got.replace("\\.input\\", "/.input/");
                got = got.replace(&format!("{name}\\.input"), &format!("{name}/.input"));
            }
            let g = normalize(got.as_bytes());
            let w = normalize(&std::fs::read(edir.join(&f)).unwrap());
            if g != w {
                let line = g
                    .lines()
                    .zip(w.lines())
                    .position(|(a, b)| a != b)
                    .unwrap_or(0);
                diffs.push(format!("{name}/{f}: differs at line {}", line + 1));
            }
        }
    }
    eprintln!("{checked} outputs checked, {} differ", diffs.len());
    for x in &diffs {
        eprintln!("  {x}");
    }
    assert!(checked >= 80, "only {checked} outputs checked");
    assert!(diffs.is_empty(), "{} outputs differ", diffs.len());
}

#[test]
fn svg_page_argument_and_netlist_stdout() {
    let d = scratch("pages");
    let f = root().join("reference/corpus/examples/analog1.ps");
    let f = f.to_str().unwrap();
    let a = d.join("a.svg");
    let b = d.join("b.svg");
    assert_eq!(code(&run(&["svg", f, a.to_str().unwrap()])), 0);
    assert_eq!(code(&run(&["svg", f, b.to_str().unwrap(), "1"])), 0);
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let o = run(&["netlist", f, "spice", "-"]);
    assert_eq!(code(&o), 0);
    let want = root().join("reference/expected/examples/analog1.ps/analog1.spice");
    assert_eq!(
        normalize(&o.stdout),
        normalize(&std::fs::read(want).unwrap())
    );
    // default output name: <schematic>.<ext> in the current directory
    let o = bin()
        .current_dir(&d)
        .args(["netlist", f, "pcb"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 0);
    assert!(d.join("analog1.pcb").is_file());
}

#[test]
fn png_and_pdf() {
    let d = scratch("png");
    let f = root().join("reference/corpus/examples/analog1.ps");
    let f = f.to_str().unwrap();
    let p = d.join("a.png");
    let o = run(&["png", f, p.to_str().unwrap(), "--size", "320x200"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    let img = rxc_render::decode_png(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!((img.width, img.height), (320, 200));
    assert!(img.data.chunks(4).any(|px| px[0] < 128), "image is blank");
    let q = d.join("b.png");
    assert_eq!(
        code(&run(&["convert", f, q.to_str().unwrap(), "--dpi=50"])),
        0
    );
    let small = rxc_render::decode_png(&std::fs::read(&q).unwrap()).unwrap();
    let r = d.join("c.png");
    assert_eq!(
        code(&run(&["convert", f, r.to_str().unwrap(), "--dpi", "100"])),
        0
    );
    let big = rxc_render::decode_png(&std::fs::read(&r).unwrap()).unwrap();
    assert!(big.width > small.width && big.height > small.height);
    let pdf = d.join("a.pdf");
    assert_eq!(code(&run(&["convert", f, pdf.to_str().unwrap()])), 0);
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
    let eps = d.join("a.eps");
    assert_eq!(code(&run(&["convert", f, eps.to_str().unwrap()])), 0);
    assert!(std::fs::read(&eps).unwrap().starts_with(b"%!PS-Adobe"));
}

#[test]
fn run_script_argv_exit_and_errors() {
    let d = scratch("run");
    let analog1 = root().join("reference/corpus/examples/analog1.ps");
    let script = d.join("s.tcl");
    std::fs::write(
        &script,
        r#"
puts "argc=$argc argv=$argv argv0=[file tail $argv0]"
xcircuit::page load [lindex $argv 0]
puts "label=[xcircuit::page label] parts=[llength [xcircuit::object parts]]"
xcircuit::svg [file join [lindex $argv 1] out.svg]
exit [expr {[file exists [file join [lindex $argv 1] out.svg]] ? 7 : 1}]
"#,
    )
    .unwrap();
    let o = run(&[
        "run",
        script.to_str().unwrap(),
        analog1.to_str().unwrap(),
        d.to_str().unwrap(),
    ]);
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(code(&o), 7, "{out} {}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("argc=2 argv="), "{out}");
    assert!(out.contains("argv0=s.tcl"), "{out}");
    assert!(out.contains("label=analog1 parts="), "{out}");
    // the SVG the script wrote equals the reference (but for the input file's path)
    let no_path = |b: Vec<u8>| -> String {
        normalize(&b)
            .lines()
            .filter(|l| !l.starts_with("File \""))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(
        no_path(std::fs::read(d.join("out.svg")).unwrap()),
        no_path(
            std::fs::read(root().join("reference/expected/examples/analog1.ps/page.svg")).unwrap()
        )
    );

    // an error: exit status 1, message and errorInfo on stderr
    std::fs::write(
        &script,
        "proc f {} { error boom }\nputs before\nf\nputs after\n",
    )
    .unwrap();
    let o = run(&["run", script.to_str().unwrap()]);
    assert_eq!(code(&o), 1);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("boom"), "{err}");
    assert!(err.contains("(procedure \"f\" line 1)"), "{err}");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "before\n");

    // a script that ends normally exits 0; a missing script fails
    std::fs::write(&script, "set x 1\n").unwrap();
    assert_eq!(code(&run(&["run", script.to_str().unwrap()])), 0);
    assert_eq!(code(&run(&["run", "/nonexistent/s.tcl"])), 1);
    // exec stays disabled
    std::fs::write(&script, "exec ls\n").unwrap();
    assert_eq!(code(&run(&["run", script.to_str().unwrap()])), 1);
}

#[test]
fn eval_prints_result() {
    let o = run(&["eval", "expr {6 * 7}"]);
    assert_eq!(code(&o), 0);
    assert_eq!(String::from_utf8_lossy(&o.stdout), "42\n");
    let o = run(&["eval", "llength [xcircuit::library directory list]"]);
    assert_eq!(code(&o), 0, "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(code(&run(&["eval", "exit 3"])), 3);
    let o = run(&["eval", "nosuchcommand"]);
    assert_eq!(code(&o), 1);
    assert!(String::from_utf8_lossy(&o.stderr).contains("invalid command name \"nosuchcommand\""));
}

/// Send `lines` to `rxcircuit mcp` and return its replies.
fn mcp(lines: &[String]) -> Vec<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut p = bin()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut i = p.stdin.take().unwrap();
    for l in lines {
        writeln!(i, "{l}").unwrap();
    }
    drop(i);
    let o = p.wait_with_output().unwrap();
    text(&o.stdout).lines().map(str::to_string).collect()
}

/// `run_command` runs every command of the program, except this server.
#[test]
fn mcp_runs_command_lines() {
    let d = scratch("mcp-run");
    let ps = plain_path(&root().join("reference/corpus/examples/analog1.ps"));
    let dir = d.display().to_string().replace('\\', "\\\\");
    let call = |args: &str, more: &str| {
        format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"run_command","arguments":{{"args":{args},"dir":"{dir}"{more}}}}}}}"#
        )
    };
    let r = mcp(&[
        call(r#"["help"]"#, ""),
        call(&format!(r#"["convert","{ps}","out.svg"]"#), ""),
        call(&format!(r#"["info","{ps}"]"#), ""),
        call(r#"["info","missing.ps"]"#, ""),
        call(r#"["mcp"]"#, ""),
        call(r#"["eval","after 9000"]"#, r#","timeout":1"#),
        call(r#"["eval","expr {6*7}"]"#, ""),
    ]);
    assert_eq!(r.len(), 7, "{r:?}");
    let ok = |i: usize| r[i].contains(r#""isError":false"#);
    assert!(ok(0), "{}", r[0]);
    for c in COMMANDS {
        assert!(r[0].contains(c), "help lacks {c}");
    }
    assert!(ok(1) && d.join("out.svg").is_file(), "{}", r[1]);
    assert!(ok(2), "{}", r[2]);
    assert!(!ok(3) && r[3].contains("exit status 1"), "{}", r[3]);
    assert!(!ok(4) && r[4].contains("this server"), "{}", r[4]);
    assert!(!ok(5) && r[5].contains("timeout"), "{}", r[5]);
    assert!(ok(6) && r[6].contains("42"), "{}", r[6]);
}

/// A path for a JSON string.
fn plain_path(p: &Path) -> String {
    common::plain(p.canonicalize().unwrap())
        .display()
        .to_string()
        .replace('\\', "\\\\")
}
