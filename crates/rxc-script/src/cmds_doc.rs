// SPDX-License-Identifier: MIT
//! Document commands: page, library, technology, symbol/schematic, netlist, svg,
//! config, undo, redo, promptsavepage.
//!
//! Ported from xcircuit src/tclxcircuit.c (xctcl_page, ParsePageArguments,
//! xctcl_library, xctcl_tech, xctcl_symschem, xctcl_netlist, xctcl_config, xctcl_undo,
//! xctcl_redo, xctcl_promptsavepage) and src/svg.c (xctcl_svg).

use crate::args::*;
use crate::cmds_elem::{append_element, parse_lib_args};
use crate::{err, ok, with_ev, Cx, Handler, Res};
use rxc_engine::{Series, CATALOG_MODE, MANHATTAN, RHOMBOIDA, RHOMBOIDX, RHOMBOIDY, TANGENTS};
use rxc_model::*;
use rxc_tcl::format_list;

pub(crate) fn handler(name: &str) -> Option<Handler> {
    Some(match name {
        "page" => page,
        "library" => library,
        "technology" => technology,
        "symbol" | "schematic" => symschem,
        "netlist" => netlist,
        "renumber" => renumber,
        "checknumbers" => checknumbers,
        "svg" => svg,
        "config" => config,
        "undo" => undo,
        "redo" => redo,
        "promptsavepage" => promptsavepage,
        _ => return None,
    })
}

fn arg(objv: &[String], i: usize) -> &str {
    objv.get(i).map(String::as_str).unwrap_or("")
}

fn bool_str(b: bool) -> String {
    (if b { "true" } else { "false" }).into()
}

// ------------------------------------------------------------------ undo / redo

fn undo(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() == 3 && arg(objv, 1) == "series" {
        match arg(objv, 2) {
            "start" => cx.e.undo_series(Series::Start),
            "end" => cx.e.undo_series(Series::End),
            "cancel" => cx.e.undo_series(Series::Cancel),
            _ => return err("Usage: undo series <start|end|cancel>"),
        }
    } else if arg(objv, 1) == "limit" && objv.len() <= 3 {
        // an Rxcircuit option: how many steps are kept
        if let Some(n) = objv.get(2) {
            let n = n.trim().parse().unwrap_or(0);
            cx.e.set_undo_limit(n).map_err(Some)?;
        }
        let n = cx.e.undo_limit().to_string();
        return cx.done(objv, Some(n));
    } else if objv.len() == 1 {
        cx.e.undo();
    } else {
        return err(wrong_args(objv, 1, "[series <start|end>"));
    }
    cx.done(objv, None)
}

fn redo(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    cx.e.redo();
    cx.done(objv, None)
}

// ------------------------------------------------------------------ page

/// `ParsePageArguments`: Ok((next, page, bare result)); Err((message, page)).
fn parse_page_args(
    cx: &mut Cx,
    objv: &[String],
) -> Result<(i32, usize, Option<String>), (String, usize)> {
    let cur = cx.e.doc.page;
    if objv.len() == 1 || (objv.len() == 2 && arg(objv, 1).is_empty()) {
        return Ok((-1, cur, Some((cur + 1).to_string())));
    }
    let name = arg(objv, 1);
    if name == "directory" {
        return Ok((0, cur, None));
    }
    match get_int(name) {
        Ok(p) => {
            if p < 1 {
                Err(("Illegal page number: zero or negative".into(), cur))
            } else if p as usize > cx.e.doc.pages.len() {
                Err((
                    "Illegal page number: page does not exist".into(),
                    p as usize - 1,
                ))
            } else {
                Ok((1, p as usize - 1, None))
            }
        }
        Err(_) => match cx.e.page_by_name(name) {
            Some(p) => Ok((1, p, None)),
            None => Ok((0, cur, None)),
        },
    }
}

const PAGE_SUB: [&str; 24] = [
    "load",
    "list",
    "import",
    "save",
    "saveonly",
    "make",
    "directory",
    "reset",
    "links",
    "fit",
    "filename",
    "label",
    "scale",
    "width",
    "height",
    "size",
    "margins",
    "bbox",
    "goto",
    "orientation",
    "encapsulation",
    "handle",
    "update",
    "changes",
];

fn page(cx: &mut Cx, objv: &[String]) -> Res {
    let mut objc = objv.len();
    let savepage = cx.e.doc.page;
    let mut force = false;
    if arg(objv, objc - 1).starts_with("-forc") {
        force = true;
        objc -= 1;
    }
    let ov: Vec<String> = objv.get(..objc).map(|s| s.to_vec()).unwrap_or_default();
    let (nidx, pageno, idx);
    match parse_page_args(cx, &ov) {
        Err((m, p)) => {
            if force && p == cx.e.doc.pages.len() {
                idx = 5;
                nidx = 0;
                pageno = savepage;
            } else {
                return err(m);
            }
        }
        Ok((n, p, bare)) => {
            if n < 0 {
                return Ok(bare);
            }
            nidx = n as usize;
            pageno = p;
            if nidx == 1 && objc == 2 {
                idx = 18;
            } else {
                match get_index(arg(objv, 1 + nidx), &PAGE_SUB, "option", false) {
                    Ok(i) => idx = i,
                    // the C code returns TCL_OK here, with the error message as result
                    Err(m) => return ok(m),
                }
            }
        }
    }
    let rest = objc - nidx;
    let exists =
        cx.e.doc
            .pages
            .get(pageno)
            .is_some_and(|p| p.pageinst.is_some());
    if !exists && !matches!(idx, 0 | 5 | 6 | 18) {
        return err("Cannot do function on non-initialized page.");
    }
    let pageobj = cx.e.doc.pages.get(pageno).and_then(|p| p.object());
    let mut result = None;
    match idx {
        21 => {
            let h = cx.e.inst_handle(rxc_engine::InstRef::Page(pageno));
            result = Some(handle_str(h));
        }
        7 => {
            if let Some(o) = pageobj {
                if let Some(ob) = cx.e.doc.obj_mut(o) {
                    ob.parts.clear();
                    ob.params.clear();
                    ob.name = format!("Page {}", pageno + 1);
                }
            }
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.filename = None;
            }
            cx.e.unselect_all();
        }
        1 => {
            let l: Vec<String> =
                cx.e.page_list()
                    .iter()
                    .map(|p| (p + 1).to_string())
                    .collect();
            result = Some(l.join(" "));
        }
        0 => {
            let mut fname = arg(objv, 2 + nidx).to_string();
            let mut i = 3 + nidx;
            while i < objc {
                let a = arg(objv, i);
                if a.starts_with("-repl") || a.starts_with("-targ") {
                    i += 1;
                } else {
                    fname.push(',');
                    fname.push_str(a);
                }
                i += 1;
            }
            if savepage != pageno {
                cx.e.new_page(pageno).map_err(Some)?;
            }
            for f in fname
                .split(',')
                .filter(|f| !f.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
            {
                let _ = with_ev!(cx, |e, ev| e.load_file(&f, ev));
            }
            // startloadfile: display the first page loaded (newpage in UNDO_MODE, so
            // that the page change is not recorded)
            let savemode = cx.e.eventmode;
            cx.e.eventmode = 1;
            let first = cx.e.doc.page;
            let _ = cx.e.new_page(first);
            cx.e.eventmode = savemode;
            if savepage != pageno {
                cx.e.new_page(savepage).map_err(Some)?;
            }
        }
        2 => {
            if rest < 3 {
                return err(wrong_args(objv, 2, "option"));
            }
            let itype = get_index(
                arg(objv, 2 + nidx),
                &["xcircuit", "postscript", "background", "spice"],
                "file type",
                false,
            )
            .map_err(Some)?;
            match itype {
                0 => {
                    if rest == 3 {
                        return err("Must specify a filename to import!");
                    }
                }
                1 | 2 => {
                    if rest != 3 && rest != 4 {
                        return err("Can only specify one filename for background");
                    }
                    // the C code falls through to the one-filename check
                    if rest != 4 {
                        return err("Must specify one filename for import");
                    }
                }
                _ => {
                    if rest != 4 {
                        return err("Must specify one filename for import");
                    }
                }
            }
            match itype {
                0 => {
                    // objv[3 + nidx], then objv[i + nidx] for 4 <= i < objc (the C loop
                    // reads past the arguments when a page is given; stop at the end)
                    let mut files = vec![arg(objv, 3 + nidx).to_string()];
                    for i in 4..objc {
                        if let Some(f) = objv.get(i + nidx) {
                            files.push(f.clone());
                        }
                    }
                    let files: Vec<String> = files
                        .iter()
                        .flat_map(|f| f.split(','))
                        .filter(|f| !f.is_empty())
                        .map(str::to_string)
                        .collect();
                    if savepage != pageno {
                        cx.e.new_page(pageno).map_err(Some)?;
                    }
                    with_ev!(cx, |e, ev| e.import_files(&files, ev));
                    if savepage != pageno {
                        cx.e.new_page(savepage).map_err(Some)?;
                    }
                }
                1 | 2 => {
                    let f = arg(objv, 3 + nidx).to_string();
                    if savepage != pageno {
                        cx.e.new_page(pageno).map_err(Some)?;
                    }
                    cx.e.import_background(&f);
                    if savepage != pageno {
                        cx.e.new_page(savepage).map_err(Some)?;
                    }
                }
                _ => return err("ASG not compiled in;  function is unavailable.\n"),
            }
        }
        5 => {
            if nidx == 1 {
                return err("syntax is: \"page make [<name>]\"");
            }
            if objc != 2 && objc != 3 {
                return err(wrong_args(objv, 2, "make [<name>]"));
            }
            cx.e.new_page(255).map_err(Some)?;
            if objc == 3 {
                let n = arg(objv, 2).to_string();
                if let Some(o) = cx.e.top_obj() {
                    if let Some(ob) = cx.e.doc.obj_mut(o) {
                        ob.name = n;
                    }
                }
            }
            cx.e.printname();
        }
        3 | 4 => {
            if rest > 3 {
                return err(wrong_args(objv, 2, "[filename]"));
            }
            let filename = if rest == 3 {
                let f = arg(objv, nidx + 2).to_string();
                // (the C code compares with a NULL file name here and crashes)
                if let Some(cur) = cx.e.doc.pages.get(pageno).and_then(|p| p.filename.clone()) {
                    if cur != f {
                        cx.e.wprintf(format!(
                            "Warning:  Filename is \"{cur}\" but will be saved as \"{f}\"\n"
                        ));
                    }
                }
                f
            } else {
                match cx.e.doc.pages.get(pageno).and_then(|p| p.filename.clone()) {
                    Some(f) => f,
                    None => {
                        cx.e.fprintf("Warning:  Filename created to match object name\n");
                        pageobj
                            .map(|o| cx.e.doc.name(o).to_string())
                            .unwrap_or_default()
                    }
                }
            };
            // Rxcircuit: a file that was not written is an error (XCircuit only prints)
            if let Err(m) = with_ev!(cx, |e, ev| e.save_page(pageno, &filename, ev)) {
                if m.starts_with("Can't open file") {
                    return err(m);
                }
            }
        }
        8 => {
            let linktype = if rest == 2 {
                2
            } else {
                get_index(
                    arg(objv, 2 + nidx),
                    &[
                        "independent",
                        "dependent",
                        "total",
                        "linked",
                        "pagedependent",
                        "all",
                        "pending",
                        "sheet",
                        "load",
                    ],
                    "link type",
                    false,
                )
                .map_err(Some)?
            };
            let multi = if linktype >= 6 && linktype != 7 {
                0
            } else {
                let t = with_ev!(cx, |e, ev| e.page_totals(pageno, ev));
                let mut m = 0;
                for (i, c) in t.iter().enumerate() {
                    if *c > 0 {
                        m += 1;
                        if linktype == 7 && i == pageno {
                            break;
                        }
                    }
                }
                m
            };
            result = Some(multi.to_string());
        }
        6 => {}
        18 => {
            cx.e.new_page(pageno).map_err(Some)?;
        }
        22 => {
            with_ev!(cx, |e, ev| rxc_text::bbox::calcbbox_page(
                &mut e.doc, pageno, ev
            ));
        }
        17 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "bbox [all]"));
            }
            let Some(pi) = cx.e.doc.pages.get(pageno).and_then(|p| p.pageinst.clone()) else {
                return err("Cannot do function on non-initialized page.");
            };
            let b = pi.bbox;
            let s = if rest == 3 {
                pi.schembbox.unwrap_or(b)
            } else {
                b
            };
            let x0 = s.lowerleft.x.min(b.lowerleft.x);
            let y0 = s.lowerleft.y.min(b.lowerleft.y);
            let x1 =
                (s.lowerleft.x as i32 + s.width as i32).max(b.lowerleft.x as i32 + b.width as i32);
            let y1 = (s.lowerleft.y as i32 + s.height as i32)
                .max(b.lowerleft.y as i32 + b.height as i32);
            return cx.done(objv, Some(format!("{{{x0} {y0}}} {{{x1} {y1}}}")));
        }
        15 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "size ?\"width x height\"?"));
            }
            let Some(pg) = cx.e.doc.pages.get(pageno).cloned() else {
                return err("No such page");
            };
            let cm = pg.coordstyle == CM;
            if rest == 2 {
                let cf: f32 = if cm { 28.346_457 } else { 72.0 };
                let r = format!(
                    "{} x {} {}",
                    fmt_f32(pg.pagesize.x as f32 / cf),
                    fmt_f32(pg.pagesize.y as f32 / cf),
                    if cm { "cm" } else { "in" }
                );
                return cx.done(objv, Some(r));
            }
            let spec = arg(objv, 2 + nidx).to_string();
            let parts: Vec<&str> = spec.split(['x', 'X']).collect();
            if let [w, h] = parts.as_slice() {
                let num = |s: &str| -> Option<f32> {
                    let t = s
                        .trim()
                        .trim_end_matches("in")
                        .trim_end_matches("cm")
                        .trim();
                    t.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0)
                };
                if let (Some(w), Some(h)) = (num(w), num(h)) {
                    let cf = if spec.contains("cm") {
                        28.346_457
                    } else {
                        72.0
                    };
                    if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                        p.pagesize = Point::new(
                            rxc_geom::to_short((w * cf) as f64),
                            rxc_geom::to_short((h * cf) as f64),
                        );
                    }
                }
            }
        }
        16 => {
            if rest == 2 {
                let m =
                    cx.e.doc
                        .pages
                        .get(pageno)
                        .map(|p| p.margins)
                        .unwrap_or_default();
                return cx.done(
                    objv,
                    Some(format!(
                        "{} {}",
                        fmt_double(m.x as f64 / 72.0),
                        fmt_double(m.y as f64 / 72.0)
                    )),
                );
            }
            let w = get_double(arg(objv, 2 + nidx)).map_err(Some)?;
            let h = if rest == 4 {
                get_double(arg(objv, 3 + nidx)).map_err(Some)?
            } else {
                w
            };
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.margins = Point::new((w * 72.0) as i16, (h * 72.0) as i16);
            }
        }
        13 | 14 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(
                    objv,
                    1,
                    if idx == 14 {
                        "height ?output_height?"
                    } else {
                        "output_width"
                    },
                ));
            }
            let Some(pg) = cx.e.doc.pages.get(pageno).cloned() else {
                return err("No such page");
            };
            let Some(pi) = pg.pageinst.clone() else {
                return err("No such page");
            };
            let cf = if pg.coordstyle == CM {
                28.346_457_f64
            } else {
                72.0
            };
            let size = if idx == 14 {
                rxc_text::bbox::toplevelheight(&pi).0
            } else {
                rxc_text::bbox::toplevelwidth(&pi).0
            };
            if rest == 2 {
                let v = size as f64
                    * rxc_format::reader::getpsscale(&cx.e.doc, pg.outscale, pageno) as f64
                    / cf;
                return cx.done(objv, Some(fmt_double(v)));
            }
            let v = get_double(arg(objv, 2 + nidx)).map_err(Some)?;
            let dim = pageobj
                .and_then(|o| cx.e.doc.obj(o))
                .map(|o| {
                    if idx == 14 {
                        o.bbox.height
                    } else {
                        o.bbox.width
                    }
                })
                .unwrap_or(0);
            if v <= 0.0 || dim == 0 {
                return err(if idx == 14 {
                    "Illegal height value"
                } else {
                    "Illegal width value"
                });
            }
            let s = (v * cf)
                / dim as f64
                / rxc_format::reader::getpsscale(&cx.e.doc, 1.0, pageno) as f64;
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.outscale = s as f32;
            }
        }
        12 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "output_scale"));
            }
            if rest == 2 {
                let s =
                    cx.e.doc
                        .pages
                        .get(pageno)
                        .map(|p| p.outscale)
                        .unwrap_or(1.0);
                return cx.done(objv, Some(fmt_f32(s)));
            }
            let v = get_double(arg(objv, 2 + nidx)).map_err(Some)?;
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                if p.outscale == v as f32 {
                    return Ok(None);
                }
                p.outscale = v as f32;
            }
        }
        19 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "orientation"));
            }
            if rest == 2 {
                let o = cx.e.doc.pages.get(pageno).map(|p| p.orient).unwrap_or(0);
                return cx.done(objv, Some(o.to_string()));
            }
            let v = get_int(arg(objv, 2 + nidx)).map_err(Some)?;
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.orient = v as i16;
            }
        }
        20 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "encapsulation"));
            }
            if rest == 2 {
                let m = cx.e.doc.pages.get(pageno).map(|p| p.pmode).unwrap_or(0);
                return cx.done(objv, Some(if m & 1 != 0 { "full" } else { "eps" }.into()));
            }
            let m = get_index(
                arg(objv, 2 + nidx),
                &["eps", "full"],
                "encapsulation",
                false,
            )
            .map_err(Some)?;
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.pmode = (p.pmode & 2) | m as i16;
            }
        }
        11 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "label ?name?"));
            }
            if rest == 2 {
                let n = pageobj
                    .map(|o| cx.e.doc.name(o).to_string())
                    .unwrap_or_default();
                return cx.done(objv, Some(n));
            }
            let n = arg(objv, 2 + nidx).to_string();
            if !cx.e.rename_page(pageno, &n) {
                return Ok(None);
            }
        }
        10 => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "filename ?name?"));
            }
            if rest == 2 {
                let f =
                    cx.e.doc
                        .pages
                        .get(pageno)
                        .and_then(|p| p.filename.clone())
                        .unwrap_or_default();
                return cx.done(objv, Some(f));
            }
            let mut n = arg(objv, 2 + nidx).to_string();
            if !n.is_empty() {
                let root = rxc_model::path::basename(&n);
                if !root.contains('.') {
                    n.push_str(".ps");
                }
            }
            if n.is_empty() {
                result = Some("Warning:  No filename!".into());
            }
            if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                p.filename = Some(n);
            }
        }
        9 => {
            if rest > 3 {
                return err(wrong_args(objv, 1, "fit ?true|false?"));
            } else if rest == 3 {
                let b = get_bool(arg(objv, 2 + nidx)).map_err(Some)?;
                if let Some(p) = cx.e.doc.pages.get_mut(pageno) {
                    if b {
                        p.pmode |= 2;
                    } else {
                        p.pmode &= 1;
                    }
                }
            } else {
                let m = cx.e.doc.pages.get(pageno).map(|p| p.pmode).unwrap_or(0);
                result = Some(bool_str(m & 2 > 0));
            }
        }
        _ => {
            if rest != 2 && rest != 3 {
                return err(wrong_args(objv, 1, "changes"));
            }
            if rest == 3 {
                let v = get_int(arg(objv, 2 + nidx)).unwrap_or(0);
                if let Some(o) = pageobj.and_then(|o| cx.e.doc.obj_mut(o)) {
                    o.changes = v as u16;
                }
            }
            let c = pageobj
                .and_then(|o| cx.e.doc.obj(o))
                .map(|o| o.changes)
                .unwrap_or(0);
            return cx.done(objv, Some(c.to_string()));
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ library

fn library(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let (next, mut libnum, bare) = parse_lib_args(cx, objv).map_err(Some)?;
    if next < 0 {
        return Ok(bare);
    }
    let mut nidx = next as usize;
    let sub = [
        "load",
        "make",
        "directory",
        "next",
        "goto",
        "override",
        "handle",
        "import",
        "list",
        "compose",
    ];
    let mut filename: Option<String> = None;
    let mut result = None;
    let idx: i32;
    if objc - nidx > 5 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    } else if objc <= 1 + nidx {
        if objc > 1 && get_int(arg(objv, 1)).is_ok() {
            result = Some(cx.e.library_name(libnum.max(0) as usize));
        } else {
            result = Some((libnum + 1).to_string());
        }
        idx = -1;
    } else {
        match get_index(arg(objv, 1 + nidx), &sub, "option", false) {
            Ok(i) => idx = i as i32,
            Err(_) => {
                let nv: Vec<String> = objv.get(1..).map(|s| s.to_vec()).unwrap_or_default();
                let (n2, l2, _) = parse_lib_args(cx, &nv).map_err(Some)?;
                nidx = n2.max(0) as usize;
                libnum = l2;
                idx = 0;
                filename = Some(arg(objv, 1).to_string());
            }
        }
    }
    let nlibs = cx.e.doc.libs.len() as i32;
    if libnum < 0 {
        libnum = nlibs - 1;
    }
    match idx {
        0 => {
            if objc < 3 + nidx {
                return err(wrong_args(objv, 1, "option ?arg ...?"));
            }
            let f = filename.unwrap_or_else(|| arg(objv, 2 + nidx).to_string());
            let lib = if libnum > nlibs - 1 {
                cx.e.create_library(None)
            } else {
                libnum as usize
            };
            let okd = with_ev!(cx, |e, ev| e.load_library(lib, &f, ev));
            if !okd {
                return err("Error loading library.\n");
            }
        }
        7 => {
            if objc != 4 + nidx {
                return err(wrong_args(objv, 1, "option ?arg ...?"));
            }
            let f = filename
                .clone()
                .unwrap_or_else(|| arg(objv, 2 + nidx).to_string());
            let objname = arg(objv, 3 + nidx).to_string();
            let lib = (libnum >= 0 && libnum < nlibs).then_some(libnum as usize);
            with_ev!(cx, |e, ev| e.import_from_library(lib, &f, &objname, ev)).map_err(Some)?;
        }
        8 => {
            let last = arg(objv, objc - 1);
            let hid = if last.starts_with("-vis") {
                1
            } else if last.starts_with("-hid") {
                2
            } else {
                3
            };
            let objs =
                cx.e.doc
                    .libs
                    .get(libnum as usize)
                    .map(|l| l.objects.clone())
                    .unwrap_or_default();
            let mut l = Vec::new();
            for o in objs {
                let Some(ob) = cx.e.doc.obj(o) else { continue };
                if (ob.hidden && hid & 2 != 0) || (!ob.hidden && hid & 1 != 0) {
                    l.push(ob.name.clone());
                }
            }
            result = Some(format_list(&l));
        }
        6 => {
            if objc == 3 + nidx || objc == 2 + nidx {
                let want = (objc == 3 + nidx).then(|| arg(objv, objc - 1).to_string());
                let lib = libnum as usize;
                let objs: Vec<ObjId> =
                    cx.e.doc
                        .libs
                        .get(lib)
                        .map(|l| l.instlist.iter().map(|(i, _)| i.thisobject).collect())
                        .unwrap_or_default();
                let mut l = Vec::new();
                for (idx, o) in objs.into_iter().enumerate() {
                    if want.as_deref().is_none_or(|w| cx.e.doc.name(o) == w) {
                        let h = cx.e.inst_handle(rxc_engine::InstRef::Lib { lib, idx });
                        l.push(handle_str(h));
                    }
                }
                result = Some(format_list(&l));
            } else {
                return err(wrong_args(objv, 1, "option ?arg ...?"));
            }
        }
        9 => {
            let lib = libnum.max(0) as usize;
            with_ev!(cx, |e, ev| e.compose_library(lib, ev));
        }
        1 => {
            if nidx == 1 {
                return err("syntax is: library make [<name>]");
            }
            let mut lib = libnum as usize;
            if libnum == nlibs - 1 {
                lib = cx.e.create_library(None);
            }
            if objc == 3 {
                let n = arg(objv, 2).to_string();
                cx.e.rename_library(lib, &n);
            }
        }
        2 => {
            if nidx == 0 && objc == 2 {
            } else if nidx == 0 && objc == 3 && arg(objv, 2) == "list" {
                let n = cx.e.doc.libs.len();
                let l: Vec<String> = (0..n).map(|i| cx.e.library_name(i)).collect();
                result = Some(format_list(&l));
            } else {
                return err("syntax is: library directory [list]");
            }
        }
        3 | 4 => {
            let mut lib = libnum.max(0) as usize;
            if idx == 3 {
                let cur = cx.e.top_obj().and_then(|o| cx.e.is_library(o));
                lib = cur.map(|c| c + 1).unwrap_or(0);
                if lib >= cx.e.doc.libs.len() {
                    lib = 0;
                }
            }
            with_ev!(cx, |e, ev| e.library_goto(lib, ev));
        }
        5 => {
            cx.e.flags |= rxc_engine::LIBOVERRIDE;
            return Ok(None);
        }
        _ => {}
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ technology

fn technology(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc < 2 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let sub = [
        "save",
        "list",
        "objects",
        "filename",
        "changed",
        "used",
        "prefer",
        "writable",
        "writeable",
    ];
    let idx = get_index(arg(objv, 1), &sub, "option", false).map_err(Some)?;
    let mut nsptr: Option<usize> = None;
    let mut usertech = false;
    let tech = arg(objv, 2).to_string();
    if idx != 1 && idx != 5 {
        if objc <= 2 {
            return err(wrong_args(objv, 1, "<option> technology ?args ...?"));
        }
        nsptr =
            cx.e.doc
                .technologies
                .iter()
                .position(|t| t.technology == tech);
        match nsptr {
            None => {
                if idx != 2 || objc <= 3 {
                    if !tech.contains("none") && !tech.contains("user") && !tech.contains("default")
                    {
                        return err("Error:  Unknown technology name!");
                    }
                    usertech = true;
                }
            }
            Some(i) => {
                let t =
                    cx.e.doc
                        .technologies
                        .get(i)
                        .map(|t| t.technology.clone())
                        .unwrap_or_default();
                if t.is_empty() || t == "(user)" {
                    usertech = true;
                }
            }
        }
    }
    let mut result = None;
    match idx {
        1 => {
            let l: Vec<String> =
                cx.e.doc
                    .technologies
                    .iter()
                    .map(|t| t.technology.clone())
                    .collect();
            result = Some(format_list(&l));
        }
        5 => {
            let nv: Vec<String> = objv.get(1..).map(|s| s.to_vec()).unwrap_or_default();
            let pageno = match parse_page_args(cx, &nv) {
                Ok((_, p, _)) => p,
                Err((m, _)) => return err(m),
            };
            let totals = with_ev!(cx, |e, ev| e.page_totals(pageno, ev));
            let mut used: Vec<usize> = Vec::new();
            let mut l = Vec::new();
            for (j, c) in totals.iter().enumerate() {
                if *c <= 0 {
                    continue;
                }
                let Some(po) = cx.e.doc.pages.get(j).and_then(|p| p.object()) else {
                    continue;
                };
                let parts =
                    cx.e.doc
                        .obj(po)
                        .map(|o| o.parts.clone())
                        .unwrap_or_default();
                for el in parts {
                    if let Kind::Instance(i) = &el.kind {
                        if let Some(t) = cx.e.object_technology(i.thisobject) {
                            let name =
                                cx.e.doc
                                    .technologies
                                    .get(t)
                                    .map(|x| x.technology.clone())
                                    .unwrap_or_default();
                            if name.is_empty() {
                                continue;
                            }
                            if !used.contains(&t) {
                                used.push(t);
                                l.push(name);
                            }
                        }
                    }
                }
            }
            result = Some(format_list(&l));
        }
        2 => {
            if objc > 3 {
                let names: Vec<String> = if objc == 4 {
                    list(arg(objv, 3)).map_err(Some)?
                } else {
                    objv.get(3..).map(|s| s.to_vec()).unwrap_or_default()
                };
                let mut objs = Vec::new();
                for n in &names {
                    match cx.e.name_to_object(n) {
                        Some((o, _)) => objs.push(o),
                        None => return err("No such object name"),
                    }
                }
                if nsptr.is_none() && !usertech {
                    rxc_format::reader::add_new_technology(&mut cx.e.doc, Some(&tech), None);
                }
                for o in objs {
                    let old = cx.e.doc.name(o).to_string();
                    if let Some(t) = cx.e.object_technology(o) {
                        if let Some(tt) = cx.e.doc.technologies.get_mut(t) {
                            tt.flags |= TECH_CHANGED;
                        }
                    }
                    let base = rxc_engine::edit::canonical_name(&old).to_string();
                    let new = if usertech {
                        format!("::{base}")
                    } else {
                        format!("{tech}::{base}")
                    };
                    if let Some(ob) = cx.e.doc.obj_mut(o) {
                        ob.name = new;
                    }
                }
                if let Some(t) =
                    cx.e.doc
                        .technologies
                        .iter_mut()
                        .find(|t| t.technology == tech)
                {
                    t.flags |= TECH_CHANGED;
                }
            } else {
                let mut l = Vec::new();
                let objs: Vec<ObjId> =
                    cx.e.doc
                        .libs
                        .iter()
                        .flat_map(|l| l.objects.clone())
                        .collect();
                for o in objs {
                    if cx.e.object_technology(o) == nsptr {
                        l.push(rxc_engine::edit::canonical_name(cx.e.doc.name(o)).to_string());
                    }
                }
                result = Some(format_list(&l));
            }
        }
        3 => {
            let Some(t) = nsptr else {
                return err("Valid technology is required");
            };
            if objc == 3 {
                let f =
                    cx.e.doc
                        .technologies
                        .get(t)
                        .and_then(|x| x.filename.clone());
                result = Some(f.unwrap_or_else(|| "(no associated file)".into()));
            } else if let Some(x) = cx.e.doc.technologies.get_mut(t) {
                x.filename = Some(arg(objv, 3).to_string());
            }
        }
        4 => {
            let Some(t) = nsptr else {
                return err("Valid technology is required");
            };
            if objc == 4 {
                let b = get_bool(arg(objv, 3)).map_err(|_| None::<String>)?;
                if let Some(x) = cx.e.doc.technologies.get_mut(t) {
                    if b {
                        x.flags |= TECH_CHANGED;
                    } else {
                        x.flags &= !TECH_CHANGED;
                    }
                }
            } else {
                cx.e.tech_set_changes(Some(t));
                let f = cx.e.doc.technologies.get(t).map(|x| x.flags).unwrap_or(0);
                result = Some(if f & TECH_CHANGED != 0 { "1" } else { "0" }.into());
            }
        }
        6..=8 => {
            let Some(t) = nsptr else {
                return err("Valid technology is required");
            };
            let bit = if idx == 6 { TECH_PREFER } else { TECH_READONLY };
            if objc == 3 {
                let f = cx.e.doc.technologies.get(t).map(|x| x.flags).unwrap_or(0);
                result = Some(if f & bit == 0 { "1" } else { "0" }.into());
            } else if objc == 4 {
                let b = get_bool(arg(objv, 3)).unwrap_or(false);
                if let Some(x) = cx.e.doc.technologies.get_mut(t) {
                    if !b {
                        x.flags |= bit;
                    } else {
                        x.flags &= !bit;
                    }
                }
            }
        }
        _ => {
            let fname =
                cx.e.doc
                    .technologies
                    .get(nsptr.unwrap_or(usize::MAX))
                    .and_then(|t| t.filename.clone());
            let filename = if objc == 4 {
                arg(objv, 3).to_string()
            } else {
                match fname {
                    Some(f) => f,
                    None => return err("Error:  Filename is required."),
                }
            };
            let tname = if usertech { None } else { Some(tech.clone()) };
            let bytes = with_ev!(cx, |e, ev| rxc_format::writer::savetechnology_bytes(
                &mut e.doc,
                ev,
                tname.as_deref()
            ));
            if let Err(x) = std::fs::write(&filename, bytes) {
                cx.e.wprintf(format!("Error: {x}"));
            }
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ symbol / schematic

fn symschem(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc == 1 || objc > 4 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let idx = get_index(
        arg(objv, 1),
        &["associate", "disassociate", "make", "goto", "get", "type"],
        "option",
        false,
    )
    .map_err(Some)?;
    const STYPES: [&str; 6] = [
        "primary",
        "secondary",
        "trivial",
        "symbol",
        "fundamental",
        "nonetwork",
    ];
    let Some(top) = cx.e.top_obj() else {
        return err("No current object");
    };
    let (symschem, schemtype, name) =
        cx.e.doc
            .obj(top)
            .map(|o| (o.symschem, o.schemtype, o.name.clone()))
            .unwrap_or((None, PRIMARY, String::new()));
    let mut result = None;
    match idx {
        0 => {
            if objc == 3 {
                let n = arg(objv, 2);
                let other = if schemtype == PRIMARY {
                    match cx.e.name_to_object(n) {
                        Some((o, _)) => o,
                        None => return err("Name is not a known object"),
                    }
                } else {
                    match cx
                        .e
                        .page_by_name(n)
                        .and_then(|p| cx.e.doc.pages.get(p))
                        .and_then(|p| p.object())
                    {
                        Some(o) => o,
                        None => return err("Name is not a known page label"),
                    }
                };
                if other == top {
                    return Err(None);
                }
                if let Some(o) = cx.e.doc.obj_mut(top) {
                    o.symschem = Some(other);
                }
                if let Some(o) = cx.e.doc.obj_mut(other) {
                    o.symschem = Some(top);
                    if schemtype == PRIMARY {
                        o.schemtype = SYMBOL;
                    }
                }
            }
        }
        1 => {
            if let Some(s) = symschem {
                if let Some(o) = cx.e.doc.obj_mut(s) {
                    o.symschem = None;
                }
                if let Some(o) = cx.e.doc.obj_mut(top) {
                    o.symschem = None;
                }
            }
        }
        2 => {
            if symschem.is_some() {
                cx.e.wprintf("Error:  Schematic already has an associated symbol.");
            } else if schemtype != PRIMARY {
                cx.e.wprintf("Error:  Current page is not a primary schematic.");
            } else if name.starts_with("Page ") {
                cx.e.wprintf("Error:  Schematic page must have a valid name.");
            } else {
                if objc < 3 {
                    return err("Must supply a name for the page");
                }
                let mut lib = None;
                if objc == 4 {
                    let lv: Vec<String> = objv.get(2..).map(|s| s.to_vec()).unwrap_or_default();
                    let l = parse_lib_args(cx, &lv).ok().map(|x| x.1).unwrap_or(-1);
                    if l < 0 {
                        return err("Invalid library name.");
                    }
                    lib = Some(l as usize);
                }
                let n = arg(objv, 2).to_string();
                with_ev!(cx, |e, ev| e.swapschem(true, lib, Some(&n), ev));
                return Ok(None);
            }
            return Err(None);
        }
        3 => {
            // The C code compares objv[0] with "sym"/"sch": called as
            // "xcircuit::symbol goto" it does nothing.
            let cmd = arg(objv, 0);
            let want = if schemtype == PRIMARY || schemtype == SECONDARY {
                "sym"
            } else {
                "sch"
            };
            if cmd.starts_with(want) {
                with_ev!(cx, |e, ev| e.swapschem(false, None, None, ev));
            }
        }
        4 => {
            if let Some(s) = symschem {
                let mut r = String::new();
                append_element(&mut r, cx.e.doc.name(s));
                result = Some(r);
            }
        }
        _ => {
            if objc == 3 {
                if schemtype == PRIMARY || schemtype == SECONDARY {
                    return err("Make object to change from schematic to symbol");
                }
                let t = get_index(arg(objv, 2), &STYPES, "schematic types", false).map_err(Some)?;
                if t as u8 == PRIMARY || t as u8 == SECONDARY {
                    return err("Cannot change symbol into a schematic");
                }
                if let Some(o) = cx.e.doc.obj_mut(top) {
                    o.schemtype = t as u8;
                    o.symschem = None;
                }
                if let Some(s) = symschem {
                    if let Some(o) = cx.e.doc.obj_mut(s) {
                        o.symschem = None;
                    }
                }
            } else {
                let mut r = String::new();
                append_element(
                    &mut r,
                    STYPES.get(schemtype as usize).copied().unwrap_or(""),
                );
                result = Some(r);
            }
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ netlist

/// Tcl form of a netlister value (`TclGetStringParts`, `Tcl_NewHandleObj`, lists).
fn nval(cx: &mut Cx, v: &rxc_engine::netlist::NVal) -> String {
    use rxc_engine::netlist::NVal;
    match v {
        NVal::Str(s) => s.clone(),
        NVal::Int(i) => i.to_string(),
        NVal::Double(d) => fmt_double(*d),
        NVal::Parts(p) => string_parts(p, &cx.e.doc),
        NVal::Inst(r) => match cx.e.inst_from_net(*r) {
            Some(i) => handle_str(cx.e.inst_handle(i)),
            None => "H00000000".into(),
        },
        NVal::List(l) => {
            let items: Vec<String> = l.iter().map(|x| nval(cx, x)).collect();
            format_list(&items)
        }
    }
}

// Ported from xcircuit src/tclxcircuit.c (xctcl_netlist)
fn netlist(cx: &mut Cx, objv: &[String]) -> Res {
    let mut objc = objv.len();
    if objc == 1 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let sub = [
        "write",
        "highlight",
        "unhighlight",
        "goto",
        "get",
        "select",
        "parse",
        "position",
        "make",
        "connect",
        "unconnect",
        "autonumber",
        "ratsnest",
        "update",
    ];
    let idx = get_index(arg(objv, 1), &sub, "option", false).map_err(Some)?;
    // "-quiet" anywhere among the trailing options
    let quiet = objv
        .iter()
        .skip(1)
        .rev()
        .take_while(|a| a.starts_with('-'))
        .any(|a| a.get(1..).is_some_and(|o| o.starts_with("quiet")));
    let valid = idx == 12 && with_ev!(cx, |e, ev| e.netlist_has_elements(ev));
    if !valid {
        if let Some(o) = cx.e.top_obj() {
            if cx.e.is_library(o).is_some() || cx.e.eventmode == CATALOG_MODE {
                return Err(Some(String::new()));
            }
        }
        with_ev!(cx, |e, ev| e.netlist_prepare(quiet, ev)).map_err(Some)?;
    }
    let mut result = None;
    match idx {
        0 => {
            if objc < 3 {
                return err(wrong_args(
                    objv,
                    1,
                    "write format [extension] [spice_end] [-option]",
                ));
            }
            let fmt = arg(objv, 2).to_string();
            let mut mode: Option<String> = None;
            let last = arg(objv, objc - 1);
            if let Some(opt) = last.strip_prefix('-') {
                if opt.starts_with("flat") || opt.starts_with("pseu") {
                    mode = Some(format!("{}{}", opt.get(..4).unwrap_or(""), fmt));
                } else if !opt.starts_with("hier") {
                    return err("Unknown netlist option.");
                }
                objc -= 1;
            }
            let mut spice_end = true;
            if let Ok(b) = get_bool(arg(objv, objc - 1)) {
                spice_end = b;
                objc -= 1;
            }
            let ext = if objc == 3 {
                fmt.clone()
            } else {
                arg(objv, 3).to_string()
            };
            let mode = mode.unwrap_or(fmt);
            let r = with_ev!(cx, |e, ev| e.netlist_write(&mode, &ext, spice_end, ev));
            match r {
                Ok((name, bytes)) => {
                    if let Err(x) = std::fs::write(&name, bytes) {
                        cx.e.wprintf(format!("Could not open file {name} for writing: {x}"));
                    }
                }
                Err(m) => {
                    if m == "No netlist." || m.starts_with("Check circuit") {
                        return err(m);
                    }
                }
            }
        }
        3 => {
            if objc != 2 && objc != 3 {
                return err(wrong_args(objv, 1, "goto [hierarchical-network-name]"));
            }
            let name = (objc == 3).then(|| arg(objv, 2).to_string());
            with_ev!(cx, |e, ev| e.netlist_goto(name.as_deref(), ev)).map_err(Some)?;
        }
        4 => {
            let mut o = rxc_engine::netlist::NetGetOpts::default();
            while objc > 1 && arg(objv, objc - 1).starts_with('-') {
                let opt = arg(objv, objc - 1);
                let rest = opt.get(1..).unwrap_or("");
                if rest.starts_with("up") {
                    o.up = true;
                } else if rest.starts_with("hier") {
                    o.hier = true;
                } else if rest.starts_with("canon") {
                    o.canon = true;
                } else if rest.starts_with("quiet") {
                    o.quiet = true;
                } else if rest.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
                    break; // sscanf "%hd": a negative point position
                }
                objc -= 1;
            }
            if objc != 2 && objc != 3 {
                return err(wrong_args(
                    objv,
                    1,
                    "get [selected|here|<name>] [-up][-hier][-canon][-quiet]",
                ));
            }
            use rxc_engine::netlist::NetQuery;
            let a2 = arg(objv, 2).to_string();
            let q = if objc == 3 && a2 == "here" {
                with_ev!(cx, |e, ev| e
                    .select_at_cursor(POLYGON | LABEL | OBJINST, ev));
                NetQuery::Selected
            } else if objc == 2 || a2 == "selected" {
                NetQuery::Selected
            } else if let Ok(p) = get_position(&a2, cx.e.cursor) {
                NetQuery::Point(p)
            } else {
                NetQuery::Pin(a2)
            };
            let r = with_ev!(cx, |e, ev| e.netlist_get(q, o, ev)).map_err(Some)?;
            result = Some(match r {
                rxc_engine::netlist::NetGet::Name(n) => n,
                rxc_engine::netlist::NetGet::Names(v) => format_list(&v),
            });
        }
        6 => {
            if objc != 3 {
                return err(wrong_args(objv, 1, "parse <mode>"));
            }
            let mode = arg(objv, 2).to_string();
            result = Some(with_ev!(cx, |e, ev| e.netlist_parse(&mode, ev)));
        }
        10 => {
            if objc != 2 && objc != 3 {
                return err(wrong_args(objv, 1, "unconnect [<secondary>]"));
            }
            let s2 = (objc == 3).then(|| arg(objv, 2).to_string());
            with_ev!(cx, |e, ev| e.netlist_unconnect(s2.as_deref(), ev)).map_err(Some)?;
        }
        9 => {
            if objc != 3 && objc != 4 {
                return err(wrong_args(objv, 1, "connect <primary> [<secondary>]"));
            }
            let p = arg(objv, 2).to_string();
            let s3 = (objc == 4).then(|| arg(objv, 3).to_string());
            with_ev!(cx, |e, ev| e.netlist_connect(&p, s3.as_deref(), ev)).map_err(Some)?;
        }
        2 => {
            if objc != 2 {
                return err(wrong_args(objv, 1, "(no options)"));
            }
            cx.e.unhighlight();
        }
        1 | 5 | 7 => {
            if idx == 1 && objc == 2 {
                if let Some(n) = with_ev!(cx, |e, ev| e.startconnect(ev)) {
                    result = Some(n);
                }
            } else {
                if objc < 3 {
                    return err(wrong_args(objv, 1, "network"));
                }
                let a2 = arg(objv, 2).to_string();
                if let Ok(p) = get_position(&a2, cx.e.cursor) {
                    cx.e.save = p;
                    if let Some(n) = with_ev!(cx, |e, ev| e.connectivity(ev)) {
                        result = Some(n);
                    }
                } else {
                    let mut nores = String::from("No such network ");
                    match idx {
                        1 => match with_ev!(cx, |e, ev| e.netlist_highlight(&a2, ev)) {
                            None => {
                                append_element(&mut nores, &a2);
                                result = Some(nores);
                            }
                            Some(ids) => {
                                result = Some(if ids.len() == 1 {
                                    ids.first().map(|i| i.to_string()).unwrap_or_default()
                                } else {
                                    format_list(
                                        &ids.iter().map(|i| i.to_string()).collect::<Vec<_>>(),
                                    )
                                });
                            }
                        },
                        7 => match with_ev!(cx, |e, ev| e.netlist_position(&a2, ev)) {
                            None => {
                                append_element(&mut nores, &a2);
                                result = Some(nores);
                            }
                            Some(None) => {
                                // The C code dereferences a NULL position here (crash).
                                return err("No position for network");
                            }
                            Some(Some(p)) => result = Some(format!("{} {}", p.x, p.y)),
                        },
                        _ => match with_ev!(cx, |e, ev| e.netlist_select(&a2, ev)) {
                            None => {
                                append_element(&mut nores, &a2);
                                result = Some(nores);
                            }
                            Some(hs) => {
                                result = Some(format_list(
                                    &hs.iter().map(|h| handle_str(*h)).collect::<Vec<_>>(),
                                ));
                                cx.e.refresh();
                            }
                        },
                    }
                }
            }
        }
        13 => {
            with_ev!(cx, |e, ev| e.netlist_update(quiet, ev)).map_err(Some)?;
        }
        8 => {
            let v = with_ev!(cx, |e, ev| e.netlist_make(ev)).map_err(Some)?;
            result = Some(nval(cx, &v));
        }
        11 => {
            let forget = objc == 3 && arg(objv, 2) == "-forget";
            if forget {
                with_ev!(cx, |e, ev| e.netlist_autonumber(true, ev));
            } else {
                // in reading order; C takes the order in which the parts were drawn
                with_ev!(cx, |e, ev| e.number_parts(false, ev)).map_err(Some)?;
            }
        }
        12 => {
            with_ev!(cx, |e, ev| e.netlist_ratsnest(ev));
        }
        _ => {}
    }
    cx.done(objv, result)
}

/// Rxcircuit's own commands for component numbers: name, usage, description.
pub const NUMBER_COMMANDS: [(&str, &str, &str); 2] = [
    (
        "renumber",
        "renumber",
        "Number all components again from 1, from top to bottom, then left to right, each \
         letter on its own (M1, M2, R1). Names that are not a number, such as Mbias, stay. \
         The names in the netlist change too. To number only the parts that still show \
         \"?\", use netlist autonumber.",
    ),
    (
        "checknumbers",
        "checknumbers",
        "List the components without a number (M?) and the numbers used more than once, and \
         select them in the drawing.",
    ),
];

fn renumber(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    let made = with_ev!(cx, |e, ev| e.number_parts(true, ev)).map_err(Some)?;
    let text = if made.is_empty() {
        "The components are numbered in order already.".to_string()
    } else {
        let list: Vec<String> = made.iter().map(|(a, b)| format!("{a} -> {b}")).collect();
        format!("Renumbered {}: {}", made.len(), list.join(", "))
    };
    cx.done(objv, Some(text))
}

fn checknumbers(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    let report = with_ev!(cx, |e, ev| e.check_numbers(ev)).map_err(Some)?;
    cx.done(objv, Some(report.to_string()))
}

// ------------------------------------------------------------------ svg

fn svg(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let mut loc = objc;
    let mut full = false;
    if objc > 1 {
        if let Some(o) = arg(objv, objc - 1).strip_prefix('-') {
            if o.starts_with("full") {
                full = true;
            } else {
                return err("Unknown option.\n");
            }
            loc -= 1;
        }
    }
    let src = if loc >= 2 {
        arg(objv, 1).to_string()
    } else {
        cx.e.doc
            .top()
            .map(|o| cx.e.doc.name(o).to_string())
            .unwrap_or_default()
    };
    if src.is_empty() {
        return err("No output filename.\n");
    }
    let base_at = rxc_model::path::rfind_sep(&src).map_or(0, |p| p + 1);
    let filename = match src.get(base_at..).and_then(|b| b.rfind('.')) {
        Some(d) => format!("{}svg", src.get(..base_at + d + 1).unwrap_or("")),
        None => format!("{src}.svg"),
    };
    let bytes = with_ev!(cx, |e, ev| e.svg_bytes(full, ev));
    if let Err(x) = std::fs::write(&filename, bytes) {
        cx.e.wprintf(format!("Error: {x}"));
    }
    cx.e.fprintf(format!("Saved page as SVG format file \"{filename}\"\n"));
    cx.done(objv, None)
}

// ------------------------------------------------------------------ config

const CONFIG_SUB: [&str; 31] = [
    "axis",
    "axes",
    "grid",
    "snap",
    "bbox",
    "editinplace",
    "pinpositions",
    "pinattach",
    "clipmasks",
    "boxedit",
    "pathedit",
    "linewidth",
    "colorscheme",
    "coordstyle",
    "drawingscale",
    "manhattan",
    "centering",
    "filter",
    "buschar",
    "backup",
    "search",
    "focus",
    "init",
    "delete",
    "windownames",
    "hold",
    "database",
    "suspend",
    "technologies",
    "fontnames",
    "debug",
];

fn config(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc == 1 || objc > 5 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let idx = get_index(arg(objv, 1), &CONFIG_SUB, "option", false).map_err(Some)?;
    let page = cx.e.doc.page;
    let a2 = arg(objv, 2).to_string();
    let setb = |cx: &mut Cx,
                f: &mut dyn FnMut(&mut rxc_engine::Engine, bool)|
     -> Result<(), Option<String>> {
        let b = get_bool(&a2).map_err(Some)?;
        f(cx.e, b);
        Ok(())
    };
    let mut result = None;
    match idx {
        27 => {
            if objc == 2 {
                result = Some(
                    match cx.e.globals.suspend {
                        -1 => "normal drawing",
                        0 => "drawing suspended",
                        1 => "refresh pending",
                        _ => "drawing locked",
                    }
                    .into(),
                );
            } else {
                let b = get_bool(&a2).map_err(Some)?;
                let g = &mut cx.e.globals;
                g.suspend = if !b {
                    -1
                } else if g.suspend >= 0 {
                    2
                } else {
                    0
                };
            }
        }
        26 | 29 | 30 | 22 => {}
        24 => {}
        23 => {
            if objc == 3 {
                return err("No such window\n");
            }
        }
        21 => {
            if objc == 2 {
                result = Some(".xcircuit".into());
            } else if objc == 3 {
                return err("No such xcircuit drawing window\n");
            } else {
                return err(wrong_args(objv, 2, "[window]"));
            }
        }
        0 | 1 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.settings.axeson));
            } else {
                setb(cx, &mut |e, b| e.settings.axeson = b)?;
            }
        }
        2 | 3 => {
            if objc == 2 {
                result = Some(bool_str(if idx == 2 {
                    cx.e.settings.gridon
                } else {
                    cx.e.settings.snapto
                }));
            } else if "spac".starts_with(a2.get(..4.min(a2.len())).unwrap_or(""))
                && a2.len() >= 4
                && a2.starts_with("spac")
            {
                let pg = cx.e.doc.pages.get(page).cloned().unwrap_or_default();
                let cur = if idx == 2 { pg.gridspace } else { pg.snapspace };
                if objc == 3 {
                    result = Some(measure_str(cur, &pg));
                } else {
                    let v = get_double(arg(objv, 3)).map_err(Some)? as f32;
                    if v > 0.0 && v.is_finite() {
                        if let Some(p) = cx.e.doc.pages.get_mut(page) {
                            let scale = if p.coordstyle == CM {
                                1.0 / CMSCALE
                            } else {
                                1.0 / INCHSCALE
                            };
                            let units = if p.coordstyle == 3 {
                                v
                            } else {
                                v * scale * 72.0
                                    / if p.coordstyle == CM { 28.346_457 } else { 72.0 }
                            };
                            if idx == 2 {
                                p.gridspace = units;
                            } else {
                                p.snapspace = units;
                            }
                        }
                    }
                }
            } else if idx == 2 {
                setb(cx, &mut |e, b| e.settings.gridon = b)?;
            } else {
                setb(cx, &mut |e, b| e.settings.snapto = b)?;
            }
        }
        9 => {
            let names = ["manhattan", "rhomboidx", "rhomboidy", "rhomboida", "normal"];
            let vals = [MANHATTAN, RHOMBOIDX, RHOMBOIDY, RHOMBOIDA, 0];
            if objc == 2 {
                let i = vals
                    .iter()
                    .position(|&v| v == cx.e.settings.boxedit)
                    .unwrap_or(4);
                result = Some(names[i].into());
            } else if objc != 3 {
                return err(wrong_args(objv, 2, "boxedit ?arg ...?"));
            } else {
                let i = get_index(&a2, &names, "option", false).map_err(Some)?;
                cx.e.settings.boxedit = vals[i];
            }
        }
        10 => {
            if objc == 2 {
                result = Some(
                    if cx.e.settings.pathedit == TANGENTS {
                        "tangents"
                    } else {
                        "normal"
                    }
                    .into(),
                );
            } else if objc != 3 {
                return err(wrong_args(objv, 2, "pathedit ?arg ...?"));
            } else {
                let i = get_index(&a2, &["tangents", "normal"], "option", false).map_err(Some)?;
                cx.e.settings.pathedit = if i == 0 { TANGENTS } else { 0 };
            }
        }
        11 => {
            if objc == 2 {
                let w = cx.e.doc.pages.get(page).map(|p| p.wirewidth).unwrap_or(2.0);
                result = Some(fmt_double(w as f64 / 2.0));
            } else if objc != 3 {
                return err(wrong_args(objv, 3, "linewidth"));
            } else if let Some(v) = rxc_model::cfmt::scan_f(a2.as_bytes()) {
                if let Some(p) = cx.e.doc.pages.get_mut(page) {
                    p.wirewidth = v * 2.0;
                }
            }
        }
        4 | 6 => {
            let cur = if idx == 4 {
                cx.e.settings.bboxon
            } else {
                cx.e.settings.pinpointon
            };
            if objc == 2 {
                result = Some(if cur { "visible" } else { "invisible" }.into());
            } else {
                let b = if a2.contains("visible") {
                    !a2.starts_with('i')
                } else {
                    get_bool(&a2).map_err(Some)?
                };
                if idx == 4 {
                    cx.e.settings.bboxon = b;
                } else {
                    cx.e.settings.pinpointon = b;
                }
            }
        }
        25 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.globals.hold));
            } else {
                setb(cx, &mut |e, b| e.globals.hold = b)?;
            }
        }
        5 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.settings.editinplace));
            } else {
                setb(cx, &mut |e, b| e.settings.editinplace = b)?;
            }
        }
        8 => {
            if objc == 2 {
                result = Some(
                    if cx.e.settings.showclipmasks {
                        "show"
                    } else {
                        "hide"
                    }
                    .into(),
                );
            } else {
                let b = match a2.as_str() {
                    "show" => true,
                    "hide" => false,
                    _ => get_bool(&a2).map_err(Some)?,
                };
                cx.e.settings.showclipmasks = b;
            }
        }
        7 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.settings.pinattach));
            } else {
                setb(cx, &mut |e, b| e.settings.pinattach = b)?;
            }
        }
        12 => {
            if objc == 2 {
                result = Some(
                    if cx.e.settings.invert {
                        "inverse"
                    } else {
                        "normal"
                    }
                    .into(),
                );
            } else {
                let b = match a2.as_str() {
                    "normal" | "standard" => false,
                    "inverse" | "alternate" => true,
                    _ => get_bool(&a2).map_err(Some)?,
                };
                cx.e.settings.invert = b;
            }
        }
        13 => {
            let names = [
                "decimal inches",
                "fractional inches",
                "centimeters",
                "internal units",
            ];
            if objc == 2 {
                let cs = cx.e.doc.pages.get(page).map(|p| p.coordstyle).unwrap_or(0);
                result = Some(names.get(cs as usize).copied().unwrap_or("").into());
            } else if objc != 3 {
                return err(wrong_args(objv, 2, "coordstyle ?arg ...?"));
            } else {
                let i = get_index(&a2, &names, "option", false).map_err(Some)?;
                if let Some(p) = cx.e.doc.pages.get_mut(page) {
                    p.coordstyle = i as i16;
                }
            }
        }
        14 => {
            let ds =
                cx.e.doc
                    .pages
                    .get(page)
                    .map(|p| p.drawingscale)
                    .unwrap_or_default();
            if objc == 2 {
                result = Some(format!("{} : {}", ds.x, ds.y));
            } else if objc == 3 {
                let parts: Vec<&str> = a2.split(':').collect();
                if let [x, y] = parts.as_slice() {
                    if let (Ok(x), Ok(y)) = (x.trim().parse::<i16>(), y.trim().parse::<i16>()) {
                        if x > 0 && y > 0 {
                            if let Some(p) = cx.e.doc.pages.get_mut(page) {
                                p.drawingscale = Point::new(x, y);
                            }
                        }
                    }
                }
            } else {
                return err(wrong_args(objv, 2, "drawingscale ?arg ...?"));
            }
        }
        28 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.globals.showtech));
            } else {
                setb(cx, &mut |e, b| e.globals.showtech = b)?;
            }
        }
        15 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.settings.manhatn));
            } else {
                setb(cx, &mut |e, b| e.settings.manhatn = b)?;
            }
        }
        16 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.settings.center));
            } else {
                setb(cx, &mut |e, b| e.settings.center = b)?;
            }
        }
        17 => {
            let types = [
                "instances",
                "labels",
                "polygons",
                "arcs",
                "splines",
                "paths",
                "graphics",
            ];
            if objc == 2 {
                let mut r = String::new();
                for (i, t) in types.iter().enumerate().take(6) {
                    if cx.e.settings.filter & (1 << i) != 0 {
                        append_element(&mut r, t);
                    }
                }
                result = Some(r);
            } else {
                let i = get_index(&a2, &types, "filter_type", false).map_err(Some)?;
                let bit = 1u16 << i;
                if objc == 3 {
                    result = Some(bool_str(cx.e.settings.filter & bit != 0));
                } else if arg(objv, 3) == "true" {
                    cx.e.settings.filter |= bit;
                } else {
                    cx.e.settings.filter &= !bit;
                }
            }
        }
        18 => {
            if objc == 2 {
                result = Some(format!("\\{}", cx.e.settings.buschar as char));
            } else if objc == 3 {
                let b = a2.as_bytes();
                let c = if b.first() == Some(&b'\\') {
                    b.get(1)
                } else {
                    b.first()
                };
                cx.e.settings.buschar = c.copied().unwrap_or(0);
                cx.e.doc.buschar = cx.e.settings.buschar;
            }
        }
        19 => {
            if objc == 2 {
                result = Some(bool_str(cx.e.globals.retain_backup));
            } else {
                setb(cx, &mut |e, b| e.globals.retain_backup = b)?;
            }
        }
        _ => {
            if objc < 3 {
                return err(wrong_args(objv, 2, "search files|libraries ?arg ...?"));
            }
            let i = get_index(
                &a2,
                &["files", "lib", "libs", "library", "libraries"],
                "options",
                false,
            )
            .map_err(Some)?;
            let slot = if i == 0 {
                &mut cx.e.globals.filesearchpath
            } else {
                &mut cx.e.globals.libsearchpath
            };
            if objc == 3 {
                result = Some(slot.clone().unwrap_or_default());
            } else {
                let v = arg(objv, 3);
                *slot = if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                };
            }
        }
    }
    cx.done(objv, result)
}

/// `measurestr` for a grid or snap spacing.
pub(crate) fn measure_str(v: f32, pg: &Page) -> String {
    match pg.coordstyle {
        CM => format!(
            "{:5.3} cm",
            v * CMSCALE * pg.outscale / 28.346_457 * 72.0 / 72.0
        ),
        3 => format!("{v:5.3}"),
        _ => format!("{:5.3} in", v * INCHSCALE * pg.outscale / 72.0),
    }
}

// ------------------------------------------------------------------ promptsavepage

fn promptsavepage(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() > 2 {
        return err(wrong_args(objv, 1, "[page_number]"));
    }
    let page = if objv.len() == 2 {
        get_int(arg(objv, 1)).map_err(Some)? as i64
    } else {
        cx.e.doc.page as i64
    };
    let exists = usize::try_from(page)
        .ok()
        .and_then(|p| cx.e.doc.pages.get(p))
        .is_some_and(|p| p.pageinst.is_some());
    if !exists {
        return err("Page does not exist. . . cannot save.");
    }
    let p = page as usize;
    with_ev!(cx, |e, ev| rxc_text::bbox::calcbbox_page(&mut e.doc, p, ev));
    if let Some(f) = cx.e.doc.pages.get(p).and_then(|x| x.filename.clone()) {
        let f = if f.contains('.') {
            f
        } else {
            format!("{f}.ps")
        };
        if std::path::Path::new(&f).exists() {
            cx.e.wprintf("  Warning:  File exists");
        } else {
            cx.e.wnprintf("  ");
        }
    }
    cx.done(objv, Some(page.to_string()))
}
