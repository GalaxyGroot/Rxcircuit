// SPDX-License-Identifier: MIT
//! `render_page <file.ps> <page> <out.png> [width height]`: render one page to PNG.

use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::Doc;
use rxc_render::{encode_png, render_page_rgba, RenderOptions};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: render_page <file.ps> <page> <out.png> [width height]");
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
    let page: usize = args[2].parse().unwrap_or(1);
    let mut opts = RenderOptions::default();
    if let (Some(w), Some(h)) = (args.get(4), args.get(5)) {
        opts.size = Some((w.parse().unwrap_or(100), h.parse().unwrap_or(100)));
    }
    let img = render_page_rgba(&mut doc, &mut NoEval, page.saturating_sub(1), &opts);
    if let Err(e) = std::fs::write(&args[3], encode_png(&img)) {
        eprintln!("write error: {e}");
        std::process::exit(1);
    }
}
