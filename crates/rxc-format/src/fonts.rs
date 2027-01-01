// SPDX-License-Identifier: MIT
//! Font loading (`.xfe` font description files and their `.lps` glyph libraries).
//! Ported from xcircuit src/fontfile.c (loadfontfile, findfontfile).

use crate::reader::{loadlibrary, read_file, Env, FONTLIB};
use rxc_model::cfmt::*;
use rxc_model::params::NoEval;
use rxc_model::*;

fn word_at(line: &[u8], n: usize) -> Option<String> {
    let mut i = 0;
    let mut out = None;
    for _ in 0..=n {
        match scan_word(line, i, 99) {
            Some((w, e)) => {
                out = Some(String::from_utf8_lossy(&w).into_owned());
                i = e;
            }
            None => return None,
        }
    }
    out
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_lowercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// Find a font description file (`findfontfile`): "fonts/<lowercase name>.xfe" with
/// dashes as underscores, then without the "fonts/" prefix, then without a suffix.
fn find_font_file(env: &Env, fontname: &str) -> Option<std::path::PathBuf> {
    if fontname.len() > 240 {
        return None;
    }
    let fname: String = format!("fonts/{fontname}")
        .chars()
        .map(|c| {
            if c == '-' {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    if let Some(p) = env.find(&fname[6..], ".xfe") {
        return Some(p);
    }
    if let Some(p) = env.find(&fname, ".xfe") {
        return Some(p);
    }
    if let Some(d) = fontname.rfind('-') {
        return find_font_file(env, &fontname[..d]);
    }
    None
}

/// `loadfontfile`: load a font by PostScript name (or `.xfe` file name). Returns 0 if
/// already loaded, 1 if loaded, -1 if not found.
pub fn loadfontfile(doc: &mut Doc, env: &Env, fname: &str) -> i32 {
    if doc.font_index(fname).is_some() {
        return 0;
    }
    let Some(path) =
        find_font_file(env, fname.trim_end_matches(".xfe")).or_else(|| env.find(fname, ".xfe"))
    else {
        return -1;
    };
    let Ok(data) = read_file(&path) else {
        return -1;
    };
    let saveversion = doc.version.clone();
    let mut psname: Option<String> = None;
    let mut family: Option<String> = None;
    let mut flags: u16 = 0;
    let mut fontscale: f32 = 1.0;
    let mut encoding: Option<Vec<Option<ObjId>>> = None;
    let lines: Vec<&[u8]> = data.split_inclusive(|&c| c == b'\n').collect();
    let mut li = 0;
    while li < lines.len() {
        let line = lines[li];
        li += 1;
        if line.first() == Some(&b'\n') {
            continue;
        }
        let Some(cmd) = word_at(line, 0) else {
            continue;
        };
        if cmd.starts_with('#') || cmd.starts_with('%') || cmd.starts_with(';') {
            continue;
        }
        match cmd.as_str() {
            "name:" => {
                let n = word_at(line, 1).unwrap_or_default();
                if doc.font_index(&n).is_some() {
                    return 0;
                }
                psname = Some(n);
            }
            "file:" | "load:" => {
                let f = word_at(line, 1).unwrap_or_default();
                doc.version = PROG_VERSION.to_string();
                loadlibrary(doc, env, &mut NoEval, &f, FONTLIB);
                doc.version = saveversion.clone();
            }
            "family:" => family = word_at(line, 1),
            "weight:" => {
                if lower_first(&word_at(line, 1).unwrap_or_default()) == "bold" {
                    flags |= 0x01;
                }
            }
            "shape:" => {
                let t = lower_first(&word_at(line, 1).unwrap_or_default());
                if t == "italic" || t == "oblique" || t == "slanted" {
                    flags |= 0x02;
                }
            }
            "scale:" => {
                if let Some(r) = word_at(line, 1).and_then(|w| scan_float(w.as_bytes(), 0)) {
                    fontscale = r.value;
                }
            }
            "type:" => {
                let t = lower_first(&word_at(line, 1).unwrap_or_default());
                if t == "drawn" || t == "vectored" {
                    flags |= 0x08;
                }
            }
            "derived:" => {
                let Some(enc) = &encoding else {
                    doc.msg("Font warning: \"derived\" statement must come after encoding");
                    continue;
                };
                let ps2 = word_at(line, 1).unwrap_or_default();
                let mut f = flags & 0xffe0;
                f |= 0x020;
                if lower_first(&word_at(line, 2).unwrap_or_default()) == "bold" {
                    f |= 0x1;
                }
                let sh = lower_first(&word_at(line, 3).unwrap_or_default());
                if sh == "italic" || sh == "oblique" {
                    f |= 0x2;
                }
                let ty = lower_first(&word_at(line, 4).unwrap_or_default());
                if ty == "drawn" || ty == "vectored" {
                    f |= 0x08;
                } else if ty == "special" {
                    f |= 0x10;
                }
                let fam = family
                    .clone()
                    .or_else(|| psname.clone())
                    .unwrap_or_default();
                doc.fonts.push(Font {
                    psname: ps2,
                    family: fam,
                    scale: fontscale,
                    flags: f,
                    encoding: enc.clone(),
                });
            }
            "encoding:" => {
                let t = word_at(line, 1).unwrap_or_default();
                if t == "special" || t == "Special" {
                    flags |= 0x80;
                }
                if t.contains("Latin") {
                    for i in 0..6u16 {
                        if t.contains((b'1' + i as u8) as char) {
                            flags |= (i + 2) << 7;
                            break;
                        }
                    }
                }
                if t.contains("8859-5") {
                    flags |= (6 + 2) << 7;
                }
                // the following lines list 256 glyph names
                let mut enc: Vec<Option<ObjId>> = Vec::with_capacity(256);
                while li < lines.len() && enc.len() < 256 {
                    let l = lines[li];
                    li += 1;
                    let mut i = 0;
                    while enc.len() < 256 {
                        let Some((w, e)) = scan_word(l, i, 99) else {
                            break;
                        };
                        let name = String::from_utf8_lossy(&w).into_owned();
                        let found = doc
                            .fontlib
                            .objects
                            .iter()
                            .copied()
                            .find(|&o| doc.name(o) == name);
                        if found.is_none() {
                            doc.msg(format!("Font load warning: character \"{name}\" at code position {} not found.", enc.len()));
                        }
                        enc.push(found);
                        i = e;
                    }
                }
                if enc.len() != 256 {
                    doc.msg(format!(
                        "Font load warning: Only {} characters encoded.",
                        enc.len()
                    ));
                    enc.resize(256, None);
                }
                let ps = psname.clone().unwrap_or_default();
                let fam = family.clone().unwrap_or_else(|| ps.clone());
                doc.fonts.push(Font {
                    psname: ps,
                    family: fam,
                    scale: fontscale,
                    flags,
                    encoding: enc.clone(),
                });
                encoding = Some(enc);
            }
            _ => {}
        }
    }
    1
}

/// XCircuit's startup fonts and libraries (`xcstartup.tcl` with the defaults of
/// `loadrcfile`), in the order the C program loads them, plus the default colors.
pub fn startup(doc: &mut Doc, env: &Env) {
    // Ported from xcircuit src/xcircuit.c (post_initialize): "fundamentally necessary
    // colors black and white", added before the fonts and libraries are loaded.
    for c in ["Black", "White"] {
        let px = Doc::named_color_pixel(c);
        doc.add_color_pixel(px);
    }
    loadfontfile(doc, env, "Helvetica");
    for f in [
        "times_roman.xfe",
        "times_romaniso.xfe",
        "helvetica.xfe",
        "helveticaiso.xfe",
        "courier.xfe",
        "courieriso.xfe",
        "symbol.xfe",
        "times_romaniso2.xfe",
        "courieriso2.xfe",
        "helveticaiso2.xfe",
        "times_romaniso5.xfe",
        "courieriso5.xfe",
        "helveticaiso5.xfe",
        "times_roman_cyrillic.xfe",
        "courier_cyrillic.xfe",
        "helvetica_cyrillic.xfe",
    ] {
        loadfontfile(doc, env, f);
    }
    // library make Generic / AnalogLib / ASICedu: inserted before the user library
    let user = doc.libs.pop().unwrap_or_default();
    for n in ["Generic", "AnalogLib", "ASICedu"] {
        doc.libs.push(
            Library {
                name: n.into(),
                ..Library::default()
            }
            .into(),
        );
    }
    doc.libs.push(user);
    for (lib, f) in [
        (0, "generic.lps"),
        (0, "analog.lps"),
        (0, "avlsi.lps"),
        (0, "digital.lps"),
        (0, "digitaltcl.lps"),
        (1, "analoglib3.lps"),
        (2, "analogAsicedu.lps"),
    ] {
        loadlibrary(doc, env, &mut NoEval, f, crate::reader::LIBRARY + lib);
    }
    for c in [
        "Gray40",
        "Gray60",
        "Gray80",
        "Gray90",
        "Red",
        "Blue",
        "Green2",
        "Yellow",
        "Purple",
        "SteelBlue2",
        "Red3",
        "Tan",
        "Brown",
        "#d20adc",
        "Pink",
    ] {
        let px = Doc::named_color_pixel(c);
        doc.add_color_pixel(px);
    }
}
