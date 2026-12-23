// SPDX-License-Identifier: MIT
//! Raster rendering against the reference images (P0-7): every `page*.png` in
//! reference/expected, which librsvg rendered from the C program's SVG export at 100 dpi.
//!
//! Metric (`rxc_render::compare`): ink maps (darkest channel, so the scrambled colors of
//! the batch-mode reference do not matter much), area-averaged to a grid whose longer
//! side is `GRID` pixels, blurred twice with a 3x3 box, then
//! `sum |a - b| / (sum a + sum b)` (0 = same, 1 = disjoint). Text is the main source of
//! difference: the reference uses system fonts, the renderer XCircuit's vector fonts.
//!
//! Every page must score at most `THRESHOLD`; the same rendering shifted by 4% of the
//! grid or blank must score above it on every page, and mirrored on the asymmetric pages
//! listed in `MIRROR_MUST_FAIL`.
//!
//! Run with `--release` to include the 29500x12800 case_pagesetup.ps reference.
//!
//! Set `RXC_RASTER_DUMP=<dir>` to write each rendering (`<file>@<page>.png`) and the
//! reduced reference (`<file>@<page>.ref.png`) there.

use rxc_format::Env;
use rxc_model::params::{ExprEval, TCL_ERROR, TCL_OK};
use rxc_model::Doc;
use rxc_render::compare::{grid_size, signature, signature_diff};
use rxc_render::png::{decode_png_reduced, png_info};
use rxc_render::{encode_png, render_page_rgba, Image, RenderOptions};
use std::path::{Path, PathBuf};

/// Longer side of the comparison grid.
const GRID: u32 = 200;
/// Largest accepted score.
const THRESHOLD: f64 = 0.45;
/// Pages whose mirror image must fail the comparison.
const MIRROR_MUST_FAIL: [&str; 8] = [
    "FlareLED.ps page 1",
    "analog1.ps page 1",
    "envelope.ps page 1",
    "vcoblock.ps page 1",
    "case_elements.ps page 1",
    "case_text.ps page 1",
    "case_params.ps page 1",
    "case_hier.ps page 1",
];
/// Debug builds skip references with more pixels than this (case_pagesetup.ps is
/// 29500x12800: decoding it takes about a minute unoptimized, a second optimized).
const DEBUG_MAX_PIXELS: u64 = 50_000_000;
/// References larger than this (per side) are decoded reduced.
const MAX_REF: u32 = 2048;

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

fn render(env: &Env, input: &Path, page: usize, size: (u32, u32)) -> Result<Image, String> {
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, env);
    let mut ev = ClockEval;
    rxc_format::loadfile(&mut doc, env, &mut ev, &input.to_string_lossy())
        .map_err(|e| format!("load error: {e}"))?;
    let opts = RenderOptions {
        size: Some(size),
        ..RenderOptions::default()
    };
    Ok(render_page_rgba(&mut doc, &mut ev, page - 1, &opts))
}

fn shifted(sig: &[f32], w: usize, h: usize, dx: isize, dy: isize) -> Vec<f32> {
    let mut out = vec![0f32; sig.len()];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let (sx, sy) = (x - dx, y - dy);
            if sx >= 0 && sy >= 0 && sx < w as isize && sy < h as isize {
                out[(y as usize) * w + x as usize] = sig[sy as usize * w + sx as usize];
            }
        }
    }
    out
}

fn mirrored(sig: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0f32; sig.len()];
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = sig[y * w + (w - 1 - x)];
        }
    }
    out
}

struct Score {
    name: String,
    score: f64,
    shift: f64,
    mirror: f64,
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

#[test]
fn raster_matches_reference() {
    let root = root();
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let dump = std::env::var_os("RXC_RASTER_DUMP").map(PathBuf::from);
    let mut scores: Vec<Score> = Vec::new();
    let mut failures = Vec::new();
    let mut skipped = 0usize;
    for (name, input, page, png) in pages() {
        let label = format!("{name} page {page}");
        let Ok(bytes) = std::fs::read(&png) else {
            failures.push(format!("{label}: cannot read {}", png.display()));
            continue;
        };
        let info = match png_info(&bytes) {
            Ok(i) => i,
            Err(e) => {
                failures.push(format!("{label}: {e}"));
                continue;
            }
        };
        if cfg!(debug_assertions) && info.width as u64 * info.height as u64 > DEBUG_MAX_PIXELS {
            eprintln!(
                "SKIP {label}: {}x{} reference is checked in release builds only",
                info.width, info.height
            );
            skipped += 1;
            continue;
        }
        let factor = info.width.max(info.height).div_ceil(MAX_REF).max(1);
        let reference = match decode_png_reduced(&bytes, factor) {
            Ok(i) => i,
            Err(e) => {
                failures.push(format!("{label}: {e}"));
                continue;
            }
        };
        let got = match render(&env, &input, page, (reference.width, reference.height)) {
            Ok(i) => i,
            Err(e) => {
                failures.push(format!("{label}: {e}"));
                continue;
            }
        };
        if let Some(d) = &dump {
            let base = name.rsplit('/').next().unwrap_or(&name).to_string();
            let _ = std::fs::create_dir_all(d);
            let _ = std::fs::write(d.join(format!("{base}@{page}.png")), encode_png(&got));
            let _ = std::fs::write(
                d.join(format!("{base}@{page}.ref.png")),
                encode_png(&reference),
            );
        }
        let (gw, gh) = grid_size(reference.width, reference.height, GRID);
        let sr = signature(&reference, gw, gh);
        let sg = signature(&got, gw, gh);
        let score = signature_diff(&sr, &sg);
        let d = (GRID as usize / 25).max(2) as isize;
        let shift = signature_diff(&sr, &shifted(&sg, gw, gh, d, d));
        let mirror = signature_diff(&sr, &mirrored(&sg, gw, gh));
        let blank = signature_diff(&sr, &vec![0f32; sr.len()]);
        if score > THRESHOLD {
            failures.push(format!("{label}: score {score:.3} > {THRESHOLD}"));
        }
        if shift <= THRESHOLD {
            failures.push(format!("{label}: shifted rendering passes ({shift:.3})"));
        }
        if blank <= THRESHOLD {
            failures.push(format!("{label}: blank rendering passes ({blank:.3})"));
        }
        scores.push(Score {
            name: label,
            score,
            shift,
            mirror,
        });
    }
    eprintln!("page                                   score  shifted  mirrored");
    for s in &scores {
        eprintln!(
            "{:<38} {:.3}  {:.3}    {:.3}",
            s.name, s.score, s.shift, s.mirror
        );
    }
    let mut v: Vec<f64> = scores.iter().map(|s| s.score).collect();
    v.sort_by(f64::total_cmp);
    if let (Some(min), Some(max)) = (v.first(), v.last()) {
        eprintln!(
            "raster: {} pages, score min {min:.3} median {:.3} max {max:.3} (threshold {THRESHOLD})",
            v.len(),
            v[v.len() / 2]
        );
    }
    // Mirroring must fail for drawings that are clearly not left-right symmetric
    // (symmetric ones such as border.ps, USAflag.ps or the differential amplifiers
    // legitimately pass a mirror test).
    for s in &scores {
        if MIRROR_MUST_FAIL.iter().any(|m| s.name.contains(m)) && s.mirror <= THRESHOLD {
            failures.push(format!(
                "{}: mirrored rendering passes ({:.3})",
                s.name, s.mirror
            ));
        }
    }
    for f in &failures {
        eprintln!("FAIL {f}");
    }
    assert!(scores.len() + skipped >= 30, "reference pages missing");
    assert!(failures.is_empty(), "{} failures", failures.len());
}
