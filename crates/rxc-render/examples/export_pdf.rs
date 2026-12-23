// SPDX-License-Identifier: MIT
//! `export_pdf <file.ps> <out.pdf> [page ...]`: write pages (1-based; default all) as PDF.

use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::Doc;
use rxc_render::pdf_export;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: export_pdf <file.ps> <out.pdf> [page ...]");
        std::process::exit(2);
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, &env);
    if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut NoEval, &args[1]) {
        eprintln!("load error: {e}");
        std::process::exit(1);
    }
    let mut pages: Vec<usize> = args[3..]
        .iter()
        .filter_map(|a| a.parse::<usize>().ok())
        .map(|p| p.saturating_sub(1))
        .collect();
    if pages.is_empty() {
        pages = (0..doc.pages.len()).collect();
    }
    let pdf = pdf_export(&mut doc, &mut NoEval, &pages);
    if let Err(e) = std::fs::write(&args[2], pdf) {
        eprintln!("write error: {e}");
        std::process::exit(1);
    }
}
