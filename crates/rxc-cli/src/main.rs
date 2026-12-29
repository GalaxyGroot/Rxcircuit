// SPDX-License-Identifier: MIT
//! `rxcircuit`: command-line front end (batch use without a window).

use rxc_format::Env;
use rxc_model::Doc;
use std::path::PathBuf;
use std::process::ExitCode;

mod convert;
mod help;
mod number;
mod reference;
mod script;
mod simulate;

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

/// No arguments: the overview, as an error.
fn usage() -> ExitCode {
    eprint!("{}", help::overview());
    ExitCode::from(2)
}

/// Wrong arguments to command `name`.
fn misused(name: &str) -> ExitCode {
    if let Some(c) = help::find(name) {
        eprintln!("rxcircuit: wrong arguments for \"{name}\"");
        eprintln!("usage: {}", help::usage_line(c));
        eprintln!("run `rxcircuit help {name}` for details");
    }
    ExitCode::from(2)
}

/// Print a help page.
fn show(text: &str) -> ExitCode {
    print!("{text}");
    ExitCode::SUCCESS
}

/// The exit status of a conversion.
fn finish(name: &str, r: Result<(), convert::Fail>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => f.exit(name),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    // help first: it needs no libraries, and it wins over the other arguments
    if let Some(c) = args.get(1).and_then(|a| help::find(a)) {
        if help::wanted(args.get(1..).unwrap_or_default()) {
            return show(&help::page(c));
        }
    }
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
        Some("convert") => finish("convert", convert::convert(&env, &args[2..], None)),
        Some("svg") => finish(
            "svg",
            convert::convert(&env, &args[2..], Some(convert::Kind::Svg)),
        ),
        Some("png") => finish(
            "png",
            convert::convert(&env, &args[2..], Some(convert::Kind::Png)),
        ),
        Some("netlist") => finish("netlist", convert::netlist(&env, &args[2..])),
        Some("number") => finish("number", number::number(env, &args[2..])),
        Some("simulate") => finish("simulate", simulate::simulate(env, &args[2..])),
        Some("run") if args.len() >= 3 => {
            script::run(env, script::Job::File(args[2].clone(), args[3..].to_vec()))
        }
        Some("eval") if args.len() == 3 => {
            script::run(env, script::Job::Text(rxc_model::path::typed(&args[2])))
        }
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
        // the same, for the drawing of an open window
        Some("mcp") if args.get(2).map(String::as_str) == Some("--attach") && args.len() <= 4 => {
            match rxc_ui::mcp::attach(args.get(3).map(String::as_str)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("rxcircuit mcp --attach: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("gui") => gui(env, &args[2..]),
        Some(f) if args.len() == 2 && std::path::Path::new(f).is_file() => gui(env, &args[1..]),
        Some("help" | "--help" | "-h") => match args.get(2..).unwrap_or_default() {
            [] => show(&help::overview()),
            [name] => match help::find(name) {
                Some(c) => show(&help::page(c)),
                None => {
                    eprint!("{}", help::unknown(name));
                    ExitCode::from(2)
                }
            },
            _ => misused("help"),
        },
        Some(word) => match help::find(word) {
            Some(c) => misused(c.name),
            None => {
                eprint!("{}", help::unknown(word));
                ExitCode::from(2)
            }
        },
        None => usage(),
    }
}

/// `gui [file] [--screenshot out.png] [--size WxH] [--eval tcl] [--mcp-serve [port]]`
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
                None => return misused("gui"),
            },
            "--eval" => match args.get(i + 1) {
                Some(t) => {
                    opts.eval.push(t.clone());
                    i += 1;
                }
                None => return misused("gui"),
            },
            "--mcp-serve" => {
                // a number after it is the port, anything else the next argument
                let port = args
                    .get(i + 1)
                    .filter(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()));
                opts.mcp_serve = match port.map(|p| p.parse()) {
                    None => Some(0),
                    Some(Ok(p)) => {
                        i += 1;
                        Some(p)
                    }
                    Some(Err(_)) => return misused("gui"),
                };
            }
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
                    None => return misused("gui"),
                }
            }
            f if opts.file.is_none() && !f.starts_with("--") => opts.file = Some(f.to_string()),
            _ => return misused("gui"),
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
