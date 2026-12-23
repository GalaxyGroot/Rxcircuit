// SPDX-License-Identifier: MIT
//! `rxcircuit`: command-line front end (batch use without a window).

use rxc_format::Env;
use rxc_model::Doc;
use std::path::PathBuf;
use std::process::ExitCode;

mod convert;
mod reference;
mod script;

/// Library search directories: $XCIRCUIT_LIB_DIR, then the installed library next to the
/// executable (`../Resources/lib` in a macOS bundle, `lib` or `../lib` elsewhere), then the
/// source tree's runtime/lib when it exists (development builds).
pub fn default_env() -> Env {
    let mut dirs = Vec::new();
    if let Ok(d) = std::env::var("XCIRCUIT_LIB_DIR") {
        dirs.push(PathBuf::from(d));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        for rel in ["../Resources/lib", "lib", "../lib", "../share/rxcircuit"] {
            let d = exe_dir.join(rel);
            if d.join("xcircuit.tcl").is_file() && !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib");
    if dev.is_dir() {
        dirs.push(dev);
    }
    Env { lib_dirs: dirs }
}

/// A document after XCircuit's startup (fonts, default libraries, colors).
pub fn startup_doc(env: &Env) -> Doc {
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, env);
    doc
}

const USAGE: &str = "\
usage: rxcircuit <command> [arguments]

  info <file.ps>                        page facts of a drawing
  save <in.ps> <out.ps>                 load and save again (round trip)
  convert <in.ps> <out> [options]       by the output extension: .ps/.eps (save), .svg,
                                        .png, .pdf
  svg <in.ps> <out.svg> [page]          SVG of a page (as xcircuit::svg)
  png <in.ps> <out.png> [options]       raster image of a page
  pdf <in.ps> <out.pdf> [page ...]      PDF of the given pages (default: all)
  netlist <in.ps> <format> [out]        format: spice, flatspice, sim, flatsim, pcb;
                                        out `-` is stdout, default <schematic>.<ext>;
                                        `all`: the five in one session into dir [out]
  run <script.tcl> [args ...]           run a Tcl script in batch with the xcircuit::
                                        commands (::argv, ::argc set; `exit N` sets the
                                        exit status)
  eval <tcl>                            evaluate Tcl and print the result
  mcp                                   MCP server on stdin/stdout (Claude Code)
  gui [file] [--screenshot out.png] [--size WxH] [--eval tcl]
                                        open the window (also: `rxcircuit <file>`);
                                        --eval runs Tcl in its console at startup,
                                        --screenshot saves the window after a few
                                        frames and quits
  reference <corpus-dir> <out-dir>      the reference output tree (refcheck.py compare),
                                        with the gen_scripts.tcl cases in scripts/
  help                                  this text
  --version                             print the version

options: --page N (1-based; default: the page the file opens on), --size WxH (pixels),
         --dpi D (PNG; default 100), --full (SVG at 100% size)
environment: XCIRCUIT_LIB_DIR  directory of XCircuit's libraries and fonts
exit status: 0 success, 1 failure, 2 usage error (run/eval: the script's exit status)
";

fn usage() -> ExitCode {
    eprint!("{USAGE}");
    ExitCode::from(2)
}

/// The exit status of a conversion.
fn finish(r: Result<(), convert::Fail>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => f.exit(),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let env = default_env();
    match args.get(1).map(String::as_str) {
        Some("--version" | "-V" | "version") if args.len() == 2 => {
            println!("rxcircuit {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("info") if args.len() == 3 => {
            let mut doc = startup_doc(&env);
            let mut ev = rxc_script::Evaluator::new();
            if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut ev, &args[2]) {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
            print!("{}", reference::info_text(&doc));
            if std::env::var("RXC_LOG").is_ok() {
                for l in &doc.log {
                    eprintln!("{l}");
                }
            }
            ExitCode::SUCCESS
        }
        Some("save") if args.len() == 4 => {
            let mut doc = startup_doc(&env);
            let mut ev = rxc_script::Evaluator::new();
            if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut ev, &args[2]) {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
            match rxc_format::writer::savefile(&mut doc, &env, &mut ev, 0, &args[3]) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("pdf") if args.len() >= 4 => {
            let mut doc = startup_doc(&env);
            let mut ev = rxc_script::Evaluator::new();
            if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut ev, &args[2]) {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
            let used: Vec<usize> = (0..doc.pages.len())
                .filter(|&i| doc.pages.get(i).is_some_and(|p| p.pageinst.is_some()))
                .collect();
            let mut pages = Vec::new();
            for a in &args[4..] {
                match a.parse::<usize>() {
                    Ok(p) if p >= 1 && used.contains(&(p - 1)) => pages.push(p - 1),
                    _ => {
                        let list: Vec<String> = used.iter().map(|i| (i + 1).to_string()).collect();
                        eprintln!("no page {a} (pages: {})", list.join(" "));
                        return ExitCode::FAILURE;
                    }
                }
            }
            let pdf = if pages.is_empty() {
                rxc_render::pdf_export_all(&mut doc, &mut ev)
            } else {
                rxc_render::pdf_export(&mut doc, &mut ev, &pages)
            };
            match std::fs::write(&args[3], pdf) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{}: {e}", args[3]);
                    ExitCode::FAILURE
                }
            }
        }
        Some("reference") if args.len() == 4 => reference::run(&env, &args[2], &args[3]),
        Some("convert") => finish(convert::convert(&env, &args[2..], None)),
        Some("svg") => finish(convert::convert(&env, &args[2..], Some(convert::Kind::Svg))),
        Some("png") => finish(convert::convert(&env, &args[2..], Some(convert::Kind::Png))),
        Some("netlist") => finish(convert::netlist(&env, &args[2..])),
        Some("run") if args.len() >= 3 => {
            script::run(env, script::Job::File(args[2].clone(), args[3..].to_vec()))
        }
        Some("eval") if args.len() == 3 => script::run(env, script::Job::Text(args[2].clone())),
        // MCP server over stdio (rxc-mcp); stdout carries only JSON-RPC.
        Some("mcp") if args.len() == 2 => {
            let stdin = std::io::stdin();
            match rxc_mcp::serve(stdin.lock(), std::io::stdout().lock(), env) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("rxcircuit mcp: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("gui") => gui(env, &args[2..]),
        Some(f) if args.len() == 2 && std::path::Path::new(f).is_file() => gui(env, &args[1..]),
        Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

/// `gui [file] [--screenshot out.png] [--size WxH] [--eval tcl]`
fn gui(env: rxc_format::Env, args: &[String]) -> ExitCode {
    let mut opts = rxc_ui::Options::default();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "--screenshot" => match args.get(i + 1) {
                Some(p) => {
                    opts.screenshot = Some(PathBuf::from(p));
                    i += 1;
                }
                None => return usage(),
            },
            "--eval" => match args.get(i + 1) {
                Some(t) => {
                    opts.eval.push(t.clone());
                    i += 1;
                }
                None => return usage(),
            },
            "--size" => {
                let size = args.get(i + 1).and_then(|s| {
                    let (w, h) = s.split_once('x')?;
                    let w: f32 = w.parse().ok()?;
                    let h: f32 = h.parse().ok()?;
                    ((100.0..=10000.0).contains(&w) && (100.0..=10000.0).contains(&h))
                        .then_some((w, h))
                });
                match size {
                    Some(s) => {
                        opts.size = Some(s);
                        i += 1;
                    }
                    None => return usage(),
                }
            }
            f if opts.file.is_none() && !f.starts_with("--") => opts.file = Some(f.to_string()),
            _ => return usage(),
        }
        i += 1;
    }
    match rxc_ui::run(env, opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rxcircuit gui: {e}");
            ExitCode::FAILURE
        }
    }
}
