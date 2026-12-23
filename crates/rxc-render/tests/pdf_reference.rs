// SPDX-License-Identifier: MIT
//! PDF export (P3-4) over every reference page.
//!
//! Always: each page exports as a one-page PDF whose page size is the SVG export's size in
//! points, with a cross-reference table and drawing operators, and no non-finite numbers.
//!
//! When macOS `sips` is available (it rasterizes PDF with the system's PDF renderer), the
//! PDF is also drawn and compared like the raster renderer (`raster_reference.rs`):
//! against the reference image (same metric and threshold) and against
//! `render_page_rgba` (the same drawing, so it must be much closer).
//!
//! Set `RXC_PDF_DUMP=<dir>` to keep the PDFs and their renderings.

use rxc_format::Env;
use rxc_model::params::{ExprEval, TCL_ERROR, TCL_OK};
use rxc_model::Doc;
use rxc_render::compare::{grid_size, signature, signature_diff};
use rxc_render::png::{decode_png, decode_png_reduced, png_info};
use rxc_render::raster::default_size;
use rxc_render::{pdf_export, render_page_rgba, Image, RenderOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

const GRID: u32 = 200;
/// Largest accepted score against the reference image (as for the raster renderer).
const THRESHOLD: f64 = 0.45;
/// Largest accepted score against the raster renderer's drawing of the same page.
const RASTER_THRESHOLD: f64 = 0.15;
/// Pages larger than this (points per side) are not rasterized with sips.
const SIPS_MAX_PT: u32 = 14_400;
const MAX_REF: u32 = 2048;
/// Longer side of the sips rendering: high enough that XCircuit's thin lines are wider
/// than a pixel (the system renderer widens sub-pixel lines to one pixel, the raster
/// renderer draws them with partial coverage).
const SIPS_PX: &str = "3000";

struct ClockEval;

impl ExprEval for ClockEval {
    fn eval(&mut self, script: &str) -> (i32, String) {
        if script.trim() == "clock format [clock seconds]" {
            (TCL_OK, "Mon Jan  5 12:00:00 UTC 2026".to_string())
        } else {
            (TCL_ERROR, "unsupported".to_string())
        }
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(env: &Env, input: &Path) -> Result<Doc, String> {
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, env);
    rxc_format::loadfile(&mut doc, env, &mut ClockEval, &input.to_string_lossy())
        .map_err(|e| format!("load error: {e}"))?;
    Ok(doc)
}

fn pages() -> Vec<(String, PathBuf, usize, PathBuf)> {
    let root = root();
    let mut v = Vec::new();
    for group in ["examples", "cases"] {
        let dir = root.join("reference/expected").join(group);
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        for name in names {
            let input = root.join("reference/corpus").join(group).join(&name);
            if !input.exists() {
                continue;
            }
            let Ok(files) = std::fs::read_dir(dir.join(&name)) else {
                continue;
            };
            let mut pngs: Vec<(usize, PathBuf)> = files
                .flatten()
                .filter_map(|e| {
                    let f = e.file_name().to_string_lossy().to_string();
                    let page = if f == "page.png" {
                        1
                    } else {
                        f.strip_prefix("page@")?
                            .strip_suffix(".png")?
                            .parse()
                            .ok()?
                    };
                    Some((page, e.path()))
                })
                .collect();
            pngs.sort();
            for (page, path) in pngs {
                v.push((format!("{group}/{name}"), input.clone(), page, path));
            }
        }
    }
    v
}

/// Structural checks; returns the problems found.
fn check_structure(pdf: &[u8], size: (u32, u32)) -> Vec<String> {
    let text = String::from_utf8_lossy(pdf);
    let mut bad = Vec::new();
    if !text.starts_with("%PDF-1.") {
        bad.push("no %PDF header".into());
    }
    if !text.trim_end().ends_with("%%EOF") || !text.contains("\nxref\n") {
        bad.push("no xref/trailer".into());
    }
    if !text.contains("/Count 1") {
        bad.push("not one page".into());
    }
    let mb = format!("/MediaBox [0 0 {} {}]", size.0, size.1);
    if !text.contains(&mb) {
        bad.push(format!("expected {mb}"));
    }
    if text.contains("NaN") || text.contains("inf") {
        bad.push("non-finite number".into());
    }
    bad
}

/// Rasterize the first page of a PDF with macOS sips (longer side [`SIPS_PX`]), composited
/// on white.
fn sips_render(pdf: &Path, png: &Path) -> Result<Image, String> {
    let out = Command::new("/usr/bin/sips")
        .args(["-Z", SIPS_PX, "-s", "format", "png"])
        .arg(pdf)
        .arg("--out")
        .arg(png)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    let bytes = std::fs::read(png).map_err(|e| e.to_string())?;
    let mut img = decode_png(&bytes)?;
    for px in img.data.chunks_exact_mut(4) {
        let a = px[3] as f32 / 255.0;
        for c in px.iter_mut().take(3) {
            *c = (*c as f32 * a + 255.0 * (1.0 - a) + 0.5) as u8;
        }
        px[3] = 255;
    }
    Ok(img)
}

#[test]
fn pdf_export_matches_reference() {
    let root = root();
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let sips = Path::new("/usr/bin/sips").exists();
    let dump = std::env::var_os("RXC_PDF_DUMP").map(PathBuf::from);
    let work = dump
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join(format!("rxc-pdf-{}", std::process::id())));
    let _ = std::fs::create_dir_all(&work);
    let mut failures = Vec::new();
    let mut checked = 0usize;
    let mut visual = Vec::new();
    for (name, input, page, reference_png) in pages() {
        let label = format!("{name} page {page}");
        let mut doc = match load(&env, &input) {
            Ok(d) => d,
            Err(e) => {
                failures.push(format!("{label}: {e}"));
                continue;
            }
        };
        let Some(size) = default_size(&doc, page - 1, 72.0) else {
            failures.push(format!("{label}: no page size"));
            continue;
        };
        let pdf = pdf_export(&mut doc, &mut ClockEval, &[page - 1]);
        for b in check_structure(&pdf, size) {
            failures.push(format!("{label}: {b}"));
        }
        checked += 1;
        if !sips || size.0.max(size.1) > SIPS_MAX_PT {
            continue;
        }
        let base = format!("{}@{page}", name.rsplit('/').next().unwrap_or(&name));
        let pdf_path = work.join(format!("{base}.pdf"));
        let png_path = work.join(format!("{base}.pdf.png"));
        if let Err(e) = std::fs::write(&pdf_path, &pdf) {
            failures.push(format!("{label}: {e}"));
            continue;
        }
        let got = match sips_render(&pdf_path, &png_path) {
            Ok(i) => i,
            Err(e) => {
                failures.push(format!("{label}: sips: {e}"));
                continue;
            }
        };
        let Ok(bytes) = std::fs::read(&reference_png) else {
            failures.push(format!("{label}: cannot read reference"));
            continue;
        };
        let Ok(info) = png_info(&bytes) else {
            failures.push(format!("{label}: bad reference"));
            continue;
        };
        let factor = info.width.max(info.height).div_ceil(MAX_REF).max(1);
        let Ok(reference) = decode_png_reduced(&bytes, factor) else {
            failures.push(format!("{label}: bad reference"));
            continue;
        };
        let mut doc2 = match load(&env, &input) {
            Ok(d) => d,
            Err(e) => {
                failures.push(format!("{label}: {e}"));
                continue;
            }
        };
        let opts = RenderOptions {
            size: Some((got.width, got.height)),
            ..RenderOptions::default()
        };
        let raster = render_page_rgba(&mut doc2, &mut ClockEval, page - 1, &opts);
        let (gw, gh) = grid_size(reference.width, reference.height, GRID);
        let sp = signature(&got, gw, gh);
        let vs_ref = signature_diff(&signature(&reference, gw, gh), &sp);
        let vs_raster = signature_diff(&signature(&raster, gw, gh), &sp);
        if vs_ref > THRESHOLD {
            failures.push(format!(
                "{label}: score vs reference {vs_ref:.3} > {THRESHOLD}"
            ));
        }
        if vs_raster > RASTER_THRESHOLD {
            failures.push(format!(
                "{label}: score vs raster {vs_raster:.3} > {RASTER_THRESHOLD}"
            ));
        }
        visual.push((label, vs_ref, vs_raster, pdf.len()));
    }
    if dump.is_none() {
        let _ = std::fs::remove_dir_all(&work);
    }
    if !visual.is_empty() {
        eprintln!("page                                   vs ref  vs raster  bytes");
        for (l, a, b, n) in &visual {
            eprintln!("{l:<38} {a:.3}   {b:.3}      {n}");
        }
    }
    eprintln!(
        "pdf: {checked} pages exported, {} drawn with sips",
        visual.len()
    );
    for f in &failures {
        eprintln!("FAIL {f}");
    }
    assert!(checked >= 30, "reference pages missing");
    assert!(failures.is_empty(), "{} failures", failures.len());
}
