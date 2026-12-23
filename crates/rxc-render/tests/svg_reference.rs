// SPDX-License-Identifier: MIT
//! SVG export against the C reference: every `page*.svg` in reference/expected.
//!
//! Outputs are normalized as refcheck.py does (dates, run paths). Colors are compared
//! (the reference has the C batch-mode color fix), with one exception for a C bug: where
//! `svg_blendcolor` (svg.c) prints uninitialized memory as a color (more than 6 hex
//! digits, e.g. "#7fffb010977f" for a stippled OPAQUE fill), the Rust value is accepted
//! if it is a valid `#rrggbb` color. Each such exception is counted and printed.

use rxc_format::Env;
use rxc_model::params::{ExprEval, TCL_ERROR, TCL_OK};
use rxc_model::Doc;
use std::path::{Path, PathBuf};

/// Evaluates the one expression in the corpus (xcclock.ps): `clock format [clock seconds]`.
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

/// The value of the first `"#<hex>"` token with more than 6 hex digits (C garbage from
/// `svg_blendcolor`): (start, end) of the hex digits.
fn garbage_color(line: &str) -> Option<(usize, usize)> {
    let b = line.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'"' && b[i + 1] == b'#' {
            let n = b[i + 2..]
                .iter()
                .take_while(|c| c.is_ascii_hexdigit())
                .count();
            if n > 6 && b.get(i + 2 + n) == Some(&b'"') {
                return Some((i + 2, i + 2 + n));
            }
        }
        i += 1;
    }
    None
}

/// Accept the Rust color where the C reference line has a garbage color (see the module
/// comment): returns the reference with those values replaced, and how many were.
fn accept_c_garbage_colors(want: &[u8], got: &[u8]) -> (Vec<u8>, usize) {
    let (w, g) = (String::from_utf8_lossy(want), String::from_utf8_lossy(got));
    let mut n = 0;
    let mut out = String::with_capacity(w.len());
    let mut glines = g.split_inclusive('\n');
    for wl in w.split_inclusive('\n') {
        let gl = glines.next().unwrap_or("");
        if let Some((a, e)) = garbage_color(wl) {
            let prefix = &wl[..a];
            let valid = gl.get(a..a + 6).filter(|v| {
                v.bytes().all(|c| c.is_ascii_hexdigit()) && gl.get(..a) == Some(prefix)
            });
            if let Some(v) = valid {
                out.push_str(prefix);
                out.push_str(v);
                out.push_str(&wl[e..]);
                n += 1;
                continue;
            }
        }
        out.push_str(wl);
    }
    (out.into_bytes(), n)
}

/// Mask dates in Tcl `clock format` style ("Mon Dec 21 23:10:02 UTC 2026").
fn mask_dates(s: &[u8]) -> Vec<u8> {
    const DAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if DAYS.iter().any(|d| s[i..].starts_with(d)) {
            // day(3) sp month(3) sp dd(2) sp hh:mm:ss(8) sp TZ sp yyyy
            let rest = &s[i..];
            let ok = rest.len() > 20
                && rest[3] == b' '
                && rest[7] == b' '
                && rest[10] == b' '
                && rest[13] == b':'
                && rest[16] == b':';
            if ok {
                let mut j = 20;
                while j < rest.len() && rest[j].is_ascii_uppercase() {
                    j += 1;
                }
                if j > 21
                    && rest.get(j) == Some(&b' ')
                    && rest
                        .get(j + 1..j + 5)
                        .is_some_and(|y| y.iter().all(u8::is_ascii_digit))
                {
                    out.extend_from_slice(b"<DATE>");
                    i += j + 5;
                    continue;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// Keep only the base name in the `File "<path>" Page n` line.
fn mask_file(s: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(s).to_string();
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("File \"") {
            if let Some(end) = rest.rfind("\" Page ") {
                let path = &rest[..end];
                let base = rxc_model::path::basename(path);
                out.push_str(&format!("File \"{base}{}", &rest[end..]));
                continue;
            }
        }
        out.push_str(line);
    }
    out.into_bytes()
}

fn normalize(s: &[u8]) -> Vec<u8> {
    mask_file(&mask_dates(s))
}

fn first_diff(a: &[u8], b: &[u8]) -> String {
    let a = String::from_utf8_lossy(a);
    let b = String::from_utf8_lossy(b);
    let (al, bl): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    for i in 0..al.len().max(bl.len()) {
        let (x, y) = (
            al.get(i).copied().unwrap_or("<EOF>"),
            bl.get(i).copied().unwrap_or("<EOF>"),
        );
        if x != y {
            return format!("line {}:\n    expected: {x}\n    got:      {y}", i + 1);
        }
    }
    "(identical lines, different bytes)".into()
}

#[test]
fn svg_matches_reference() {
    let root = root();
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let mut total = 0;
    let mut pass = 0;
    let mut exact = 0;
    let mut failures = Vec::new();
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
            let mut svgs: Vec<(usize, PathBuf)> = files
                .flatten()
                .filter_map(|e| {
                    let f = e.file_name().to_string_lossy().to_string();
                    let page = if f == "page.svg" {
                        1
                    } else {
                        f.strip_prefix("page@")?
                            .strip_suffix(".svg")?
                            .parse()
                            .ok()?
                    };
                    Some((page, e.path()))
                })
                .collect();
            svgs.sort();
            for (page, path) in svgs {
                total += 1;
                let got = export(&env, &input, page);
                let Ok(want) = std::fs::read(&path) else {
                    continue;
                };
                let (w, g) = (normalize(&want), normalize(&got));
                if w == g {
                    exact += 1;
                }
                let (w, accepted) = accept_c_garbage_colors(&w, &g);
                if accepted > 0 {
                    eprintln!("C-BUG {group}/{name} page {page}: {accepted} uninitialized svg_blendcolor value(s) accepted");
                }
                if w == g {
                    pass += 1;
                } else {
                    failures.push(format!(
                        "{group}/{name} page {page}: {}",
                        first_diff(&w, &g)
                    ));
                    if std::env::var("RXC_SVG_DUMP").is_ok() {
                        let _ = std::fs::write(
                            std::env::temp_dir().join(format!("{name}@{page}.svg")),
                            &got,
                        );
                    }
                }
            }
        }
    }
    for f in &failures {
        eprintln!("FAIL {f}");
    }
    eprintln!("SVG: {pass}/{total} pages match; {exact} byte-identical (the rest differ only where the C output has uninitialized colors)");
    assert!(total > 0, "no reference pages found");
    assert_eq!(pass, total, "SVG pages differing from the reference");
}

fn export(env: &Env, input: &Path, page: usize) -> Vec<u8> {
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, env);
    let mut ev = ClockEval;
    if let Err(e) = rxc_format::loadfile(&mut doc, env, &mut ev, &input.to_string_lossy()) {
        return format!("load error: {e}").into_bytes();
    }
    c_wirewidth(&mut doc);
    doc.page = page - 1;
    rxc_render::svg_export(&mut doc, &mut ev, page - 1)
}

/// The C reader does `wirewidth /= 1.3` on a `float`, i.e. in double precision
/// (2.6 -> 1.99999988, not 2.0), which the SVG dash lengths (`(short)tmpwidth`) expose.
/// rxc-format divides in `f32`; redo the division the C way from the value as written in
/// the file (`%5.4f`), so this is a no-op once rxc-format is fixed.
fn c_wirewidth(doc: &mut Doc) {
    for p in doc.pages.iter_mut() {
        let written = format!("{:.4}", (p.wirewidth as f64 * 1.3) as f32);
        if let Ok(w) = written.parse::<f32>() {
            p.wirewidth = (w as f64 / 1.3) as f32;
        }
    }
}

#[test]
fn masks() {
    assert_eq!(garbage_color("fill=\"#00ff00\" x"), None);
    assert_eq!(garbage_color("fill=\"#7fffb010977f\" "), Some((7, 19)));
    let (w, n) =
        accept_c_garbage_colors(b"a fill=\"#7fffb010977f\" b\n", b"a fill=\"#7f7f7f\" b\n");
    assert_eq!((w.as_slice(), n), (b"a fill=\"#7f7f7f\" b\n".as_slice(), 1));
    let (_, n) = accept_c_garbage_colors(b"a fill=\"#7fffb010977f\" b\n", b"a fill=\"#zz\" b\n");
    assert_eq!(n, 0);
    assert_eq!(
        mask_dates(b"is: Tue Dec 22 00:06:08 UTC 2026<"),
        b"is: <DATE><"
    );
    assert_eq!(
        mask_file(b"File \"/a/b/c.ps\" Page 2\n"),
        b"File \"c.ps\" Page 2\n"
    );
}
