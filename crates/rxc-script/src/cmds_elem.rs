// SPDX-License-Identifier: MIT
//! Element commands: element, label, polygon, spline, arc, path, instance, graphic,
//! select, deselect, delete, copy, move, rotate, flip, edit, push, pop, parameter,
//! color, fill, border, object.
//!
//! Ported from xcircuit src/tclxcircuit.c (xctcl_element, xctcl_label, xctcl_polygon,
//! xctcl_spline, xctcl_arc, xctcl_path, xctcl_instance, xctcl_graphic, xctcl_select,
//! xctcl_deselect, xctcl_delete, xctcl_copy, xctcl_move, xctcl_rotate, xctcl_flip,
//! xctcl_edit, xctcl_push, xctcl_pop, xctcl_param, xctcl_color, GetColorFromObj,
//! xctcl_dofill, xctcl_doborder, xctcl_object, getanchoring, GetParameterValue).

use crate::args::*;
use crate::{err, ok, with_ev, Cx, Handler, Res};
use rxc_engine::{
    Handle, Undo, ALL_TYPES, CATALOG_MODE, COPY_MODE, ETEXT_MODE, MOVE_MODE, TEXT_MODE,
};
use rxc_model::params::{find_param, ParamCtx};
use rxc_model::*;
use rxc_tcl::format_list;

pub(crate) fn handler(name: &str) -> Option<Handler> {
    Some(match name {
        "element" => element,
        "label" => label,
        "polygon" => polygon,
        "spline" => spline,
        "arc" => arc,
        "path" => path,
        "instance" => instance,
        "graphic" => graphic,
        "select" => select,
        "deselect" => deselect,
        "delete" => delete,
        "copy" => copy,
        "move" => move_cmd,
        "rotate" => rotate,
        "flip" => flip,
        "edit" => edit,
        "push" => push,
        "pop" => pop,
        "parameter" => parameter,
        "color" => color,
        "fill" => fill,
        "border" => border,
        "object" => object,
        _ => return None,
    })
}

fn arg(objv: &[String], i: usize) -> &str {
    objv.get(i).map(String::as_str).unwrap_or("")
}

/// `Tcl_AppendElement`
pub(crate) fn append_element(res: &mut String, el: &str) {
    if res.is_empty() {
        res.push_str(&format_list(&[el]));
    } else {
        if !res.ends_with(' ') {
            res.push(' ');
        }
        let two = format_list(&["x", el]);
        res.push_str(two.get(2..).unwrap_or(""));
    }
}

fn pea(
    cx: &mut Cx,
    objv: &[String],
    extra: Option<usize>,
    mask: u16,
) -> Result<usize, Option<String>> {
    parse_element_args(cx.e, objv, extra, mask).map_err(Some)
}

/// `SelectToTclList`
fn select_to_list(hs: &[Handle]) -> String {
    match hs {
        [h] => handle_str(*h),
        _ => format_list(&hs.iter().map(|h| handle_str(*h)).collect::<Vec<_>>()),
    }
}

/// A single value or a list (`numfound` pattern of the C code).
fn one_or_list(v: Vec<String>) -> String {
    if v.len() == 1 {
        v.into_iter().next().unwrap_or_default()
    } else {
        format_list(&v)
    }
}

fn pair(p: Point) -> String {
    format!("{} {}", p.x, p.y)
}

fn sel_elems(cx: &mut Cx) -> Vec<Element> {
    let sel = cx.e.sel.clone();
    sel.iter()
        .filter_map(|&i| cx.e.top_part(i).cloned())
        .collect()
}

// ------------------------------------------------------------------ delete / undo / move

fn delete(cx: &mut Cx, objv: &[String]) -> Res {
    pea(cx, objv, None, ALL_TYPES)?;
    if !cx.e.sel.is_empty() && cx.e.eventmode != CATALOG_MODE {
        let r = with_ev!(cx, |e, ev| e.atomic("Delete", Undo::Record, |e| {
            e.delete_command(ev);
            Ok(())
        }));
        r.map_err(Some)?;
    }
    cx.done(objv, None)
}

fn move_cmd(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(3), ALL_TYPES)?;
    if cx.e.sel.is_empty() {
        return err("Error in move setup:  nothing selected.");
    }
    let rest = objv.len().saturating_sub(nidx);
    if rest == 0 {
        cx.e.eventmode = MOVE_MODE;
        cx.e.save = cx.e.snap(cx.e.save);
    } else {
        let d = if rest == 2 {
            if arg(objv, nidx) != "relative" {
                return err(wrong_args(objv, 1, "relative {x y}"));
            }
            get_position(arg(objv, nidx + 1), cx.e.cursor)
                .map_err(|_| Some("Position must be {x y} list".to_string()))?
        } else {
            let p = get_position(arg(objv, nidx), cx.e.cursor)
                .map_err(|_| Some("Position must be {x y} list".to_string()))?;
            Point::new(p.x.wrapping_sub(cx.e.save.x), p.y.wrapping_sub(cx.e.save.y))
        };
        cx.e.move_selection(d.x, d.y);
    }
    cx.done(objv, None)
}

fn copy(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(3), ALL_TYPES)?;
    let rest = objv.len().saturating_sub(nidx);
    let mut result = None;
    if rest == 0 {
        if !cx.e.sel.is_empty() {
            with_ev!(cx, |e, ev| e.copy_selection(ev));
            if cx.e.eventmode == rxc_engine::NORMAL_MODE {
                cx.e.eventmode = COPY_MODE;
            }
        }
    } else {
        if cx.e.sel.is_empty() {
            return err("Error in copy:  nothing selected.");
        }
        let d = if rest == 2 {
            if arg(objv, nidx) != "relative" {
                return err(wrong_args(objv, 1, "relative {x y}"));
            }
            get_position(arg(objv, nidx + 1), cx.e.cursor)
                .map_err(|_| Some("Position must be {x y} list".to_string()))?
        } else {
            let p = get_position(arg(objv, nidx), cx.e.cursor)
                .map_err(|_| Some("Position must be {x y} list".to_string()))?;
            Point::new(p.x.wrapping_sub(cx.e.save.x), p.y.wrapping_sub(cx.e.save.y))
        };
        let hs = with_ev!(cx, |e, ev| e.copy_selection(ev));
        result = Some(select_to_list(&hs));
        cx.e.move_selection(d.x, d.y);
    }
    cx.done(objv, result)
}

fn flip(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(2), ALL_TYPES)?;
    let rest = objv.len().saturating_sub(nidx);
    let pos = match rest {
        2 => get_position(arg(objv, nidx + 1), cx.e.cursor).map_err(Some)?,
        1 => cx.e.cursor,
        _ => return err(wrong_args(objv, 1, "horizontal|vertical [<center>]")),
    };
    let horizontal = match arg(objv, nidx).bytes().next() {
        Some(b'h') | Some(b'H') => true,
        Some(b'v') | Some(b'V') => false,
        _ => return err("Error: options are horizontal or vertical"),
    };
    let r = with_ev!(cx, |e, ev| e.atomic("Flip", Undo::Record, |e| {
        e.flip_selection(horizontal, pos, ev);
        Ok(())
    }));
    r.map_err(Some)?;
    cx.done(objv, None)
}

fn rotate(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(2), ALL_TYPES)?;
    let rest = objv.len().saturating_sub(nidx);
    if rest == 0 {
        let mut v = Vec::new();
        for el in sel_elems(cx) {
            match &el.kind {
                Kind::Instance(i) => v.push(fmt_f32(i.rotation)),
                Kind::Label(l) => v.push(fmt_f32(l.rotation)),
                Kind::Graphic(g) => v.push(fmt_f32(g.rotation)),
                _ => {}
            }
        }
        if v.is_empty() {
            return err("Error: no object instances, graphic images, or labels selected");
        }
        return cx.done(objv, Some(one_or_list(v)));
    }
    let rval = get_int(arg(objv, nidx)).map_err(Some)?;
    let pos = match rest {
        2 => get_position(arg(objv, nidx + 1), cx.e.cursor).map_err(Some)?,
        1 => cx.e.cursor,
        _ => return err(wrong_args(objv, 1, "<angle> [<center>]")),
    };
    let r = with_ev!(cx, |e, ev| e.atomic("Rotate", Undo::Record, |e| {
        e.rotate_selection(rval as f32, pos, ev);
        Ok(())
    }));
    r.map_err(Some)?;
    cx.done(objv, None)
}

fn edit(cx: &mut Cx, objv: &[String]) -> Res {
    pea(cx, objv, None, ALL_TYPES)?;
    cx.done(objv, None)
}

fn push(cx: &mut Cx, objv: &[String]) -> Res {
    pea(cx, objv, None, OBJINST)?;
    with_ev!(cx, |e, ev| e.push(ev)).map_err(Some)?;
    cx.done(objv, None)
}

fn pop(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() != 1 {
        return err(wrong_args(objv, 1, "(no arguments)"));
    }
    cx.e.pop();
    cx.done(objv, None)
}

// ------------------------------------------------------------------ select

fn select(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() == 1 {
        let n = cx.e.sel.len().to_string();
        return cx.done(objv, Some(n));
    }
    let nidx = pea(cx, objv, Some(1), ALL_TYPES)?;
    if objv.len() != 2 {
        return err(wrong_args(objv, 1, "here | get | <element_handle>"));
    }
    let mut result = None;
    if nidx == 1 {
        let a = arg(objv, 1);
        if a == "here" {
            cx.e.save = cx.e.cursor;
            let prior = cx.e.sel.len();
            with_ev!(cx, |e, ev| e.select_at_cursor(ALL_TYPES, ev));
            let all = cx.e.selected_handles();
            result = Some(select_to_list(all.get(prior..).unwrap_or(&[])));
        } else if a == "get" {
            let all = cx.e.selected_handles();
            result = Some(select_to_list(&all));
        } else {
            return err(wrong_args(objv, 1, "here | get | <object_handle>"));
        }
    }
    cx.done(objv, result)
}

pub(crate) fn deselect(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc > 3 {
        return err(wrong_args(objv, 1, "[element_handle]"));
    }
    if objc == 3 || (objc == 2 && arg(objv, 0) == "deselect") {
        let a = arg(objv, 1);
        if a != "selected" {
            for item in list(a).map_err(Some)? {
                let h = parse_handle(&item).map_err(Some)?;
                let Some(o) = cx.e.top_obj() else {
                    return err("No such element exists.");
                };
                let Some(i) = cx.e.index_of(o, h) else {
                    return err("No such element exists.");
                };
                cx.e.sel.retain(|&s| s != i);
            }
        } else {
            cx.e.unselect_all();
        }
    } else if cx.e.eventmode == rxc_engine::NORMAL_MODE {
        // startdesel
        cx.e.unselect_all();
    }
    cx.done(objv, None)
}

// ------------------------------------------------------------------ color / fill / border

/// `GetColorFromObj` (batch mode: no X color names).
fn get_color(cx: &mut Cx, s: &str) -> Result<i32, String> {
    if s == "inherit" {
        return Ok(DEFAULTCOLOR);
    }
    match get_int(s) {
        Ok(c) => {
            if c >= cx.e.doc.colors.len() as i32 || c < DEFAULTCOLOR {
                Err("Color index out of range".into())
            } else {
                Ok(c)
            }
        }
        Err(_) => {
            let mut m = "Unknown color name ".to_string();
            append_element(&mut m, s);
            Err(m)
        }
    }
}

fn color(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(2), ALL_TYPES)?;
    let objc = objv.len();
    if nidx >= objc {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let idx = get_index(
        arg(objv, nidx),
        &["set", "index", "value", "get", "add", "override"],
        "option",
        false,
    )
    .map_err(Some)?;
    let rest = objc - nidx;
    match idx {
        0 => {
            if rest != 2 {
                return err(wrong_args(objv, 1, "set <color> | inherit"));
            }
            let c = get_color(cx, arg(objv, nidx + 1)).map_err(Some)?;
            cx.e.atomic("Color", Undo::Record, |e| {
                e.set_color(c);
                Ok(())
            })
            .map_err(Some)?;
            Ok(None)
        }
        1 => {
            if rest != 2 {
                return err(wrong_args(objv, 1, "index <color> | inherit"));
            }
            let c = get_color(cx, arg(objv, nidx + 1)).map_err(Some)?;
            ok(c.to_string())
        }
        2 => {
            if rest != 2 {
                return err(wrong_args(objv, 1, "value <color>"));
            }
            let c = get_color(cx, arg(objv, nidx + 1)).map_err(Some)?;
            if c < 0 || c as usize >= cx.e.doc.colors.len() {
                return err("Color index out of range");
            }
            ok(index_to_rgb(&cx.e.doc, c).unwrap_or_default())
        }
        3 => {
            if rest == 2 {
                if !arg(objv, nidx + 1).starts_with("-all") {
                    return err(wrong_args(objv, 1, "get [-all]"));
                }
                let mut r = String::new();
                for c in cx.e.doc.colors.iter().skip(NUMBER_OF_COLORS) {
                    append_element(
                        &mut r,
                        &format!("#{:04x}{:04x}{:04x}", c.red, c.green, c.blue),
                    );
                }
                return cx.done(objv, Some(r));
            }
            let ccol = match cx.e.sel.first().copied() {
                Some(i) => cx.e.top_part(i).map(|e| e.color).unwrap_or(DEFAULTCOLOR),
                None => cx.e.settings.color,
            };
            let r = if ccol == DEFAULTCOLOR {
                "inherit".to_string()
            } else {
                let n = cx.e.doc.colors.len();
                (NUMBER_OF_COLORS..n)
                    .find(|&i| cx.e.doc.colors.get(i).is_some_and(|c| c.pixel == ccol))
                    .unwrap_or(n)
                    .to_string()
            };
            cx.done(objv, Some(r))
        }
        4 => {
            if rest != 2 {
                return err(wrong_args(objv, 1, "add <color_name>"));
            }
            let name = arg(objv, nidx + 1);
            if name.is_empty() {
                return Err(Some(String::new()));
            }
            let c = cx.e.doc.add_color_pixel(Doc::named_color_pixel(name));
            cx.done(objv, Some(c.to_string()))
        }
        _ => {
            cx.e.flags |= rxc_engine::COLOROVERRIDE;
            Ok(None)
        }
    }
}

fn set_style(cx: &mut Cx, value: u16, mask: u16) -> i32 {
    let r = with_ev!(cx, |e, ev| e.atomic("Style", Undo::Record, |e| Ok(
        e.set_element_style(value, mask, ev)
    )));
    r.unwrap_or(-1)
}

pub(crate) fn fill(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() == 1 {
        let v = cx.e.settings.style;
        let mut r = String::new();
        append_element(
            &mut r,
            if v & OPAQUE != 0 {
                "opaque"
            } else {
                "transparent"
            },
        );
        if v & FILLED != 0 {
            append_element(&mut r, "filled");
            let f = match v & FILLSOLID {
                0 => "12",
                STIP0 => "25",
                STIP1 => "37",
                x if x == STIP1 | STIP0 => "50",
                STIP2 => "62",
                x if x == STIP2 | STIP0 => "75",
                x if x == STIP2 | STIP1 => "87",
                _ => "solid",
            };
            append_element(&mut r, f);
        } else {
            append_element(&mut r, "unfilled");
        }
        return ok(r);
    }
    let mut rval = -1;
    for a in objv.iter().skip(1) {
        match get_index(
            a,
            &["opaque", "transparent", "filled", "unfilled", "solid"],
            "fill styles",
            false,
        ) {
            Err(_) => {
                let value = get_int(a)
                    .map_err(|_| Some("Expected fill style or fillfactor 0 to 100".to_string()))?;
                let v = match value {
                    0..=5 => FILLSOLID,
                    6..=18 => FILLED,
                    19..=30 => FILLED | STIP0,
                    31..=43 => FILLED | STIP1,
                    44..=55 => FILLED | STIP0 | STIP1,
                    56..=68 => FILLED | STIP2,
                    69..=80 => FILLED | STIP2 | STIP0,
                    81..=93 => FILLED | STIP2 | STIP1,
                    94..=100 => FILLED | FILLSOLID,
                    _ => return err("Fill value should be 0 to 100"),
                };
                rval = set_style(cx, v, FILLED | FILLSOLID);
            }
            Ok(0) => rval = set_style(cx, OPAQUE, OPAQUE),
            Ok(1) => rval = set_style(cx, NORMAL, OPAQUE),
            Ok(3) => rval = set_style(cx, FILLSOLID, FILLED | FILLSOLID),
            Ok(4) => rval = set_style(cx, FILLED | FILLSOLID, FILLED | FILLSOLID),
            Ok(_) => {}
        }
    }
    if rval < 0 {
        return Err(None);
    }
    cx.done(objv, None)
}

pub(crate) fn border(cx: &mut Cx, objv: &[String]) -> Res {
    if objv.len() == 1 {
        let v = cx.e.settings.style;
        let mut l: Vec<String> = Vec::new();
        match v & (DASHED | DOTTED | NOBORDER | SQUARECAP) {
            0 => l.push("solid".into()),
            DASHED => l.push("dashed".into()),
            DOTTED => l.push("dotted".into()),
            NOBORDER => l.push("unbordered".into()),
            SQUARECAP => l.push("square-end".into()),
            _ => {}
        }
        l.push(
            if v & UNCLOSED != 0 {
                "unclosed"
            } else {
                "closed"
            }
            .into(),
        );
        if v & BBOX != 0 {
            l.push("bounding box".into());
        }
        if v & CLIPMASK != 0 {
            l.push("clipmask".into());
        }
        l.push(fmt_f32(cx.e.settings.linewidth));
        return ok(format_list(&l));
    }
    let table = [
        "solid",
        "dashed",
        "dotted",
        "none",
        "unbordered",
        "unclosed",
        "closed",
        "bbox",
        "set",
        "get",
        "square",
        "round",
        "clipmask",
    ];
    let mut result = None;
    let mut i = 1;
    let objc = objv.len();
    while i < objc {
        let idx = get_index(arg(objv, i), &table, "border style", false).map_err(Some)?;
        let mut vm: Option<(u16, u16)> = None;
        match idx {
            9 => {
                let mut v = Vec::new();
                for el in sel_elems(cx) {
                    match &el.kind {
                        Kind::Arc(a) => v.push(fmt_f32(a.width)),
                        Kind::Polygon(p) => v.push(fmt_f32(p.width)),
                        Kind::Spline(s) => v.push(fmt_f32(s.width)),
                        Kind::Path(p) => v.push(fmt_f32(p.width)),
                        _ => {}
                    }
                }
                if v.is_empty() {
                    v.push(fmt_f32(cx.e.settings.linewidth));
                }
                result = Some(one_or_list(v));
            }
            8 => {
                if objc - i != 2 {
                    return err("Error: no linewidth given.");
                }
                i += 1;
                let w = get_double(arg(objv, i))
                    .map_err(|_| Some("Error: invalid border linewidth.".to_string()))?;
                // sprintf("%f") then sscanf("%f")
                let w: f32 = format!("{w:.6}").parse().unwrap_or(w as f32);
                cx.e.atomic("Linewidth", Undo::Record, |e| {
                    e.set_line_width(w);
                    Ok(())
                })
                .map_err(Some)?;
            }
            0 => vm = Some((NORMAL, DASHED | DOTTED | NOBORDER)),
            1 => vm = Some((DASHED, DASHED | DOTTED | NOBORDER)),
            2 => vm = Some((DOTTED, DASHED | DOTTED | NOBORDER)),
            3 | 4 => vm = Some((NOBORDER, DASHED | DOTTED | NOBORDER)),
            5 => vm = Some((UNCLOSED, UNCLOSED)),
            6 => vm = Some((NORMAL, UNCLOSED)),
            10 => vm = Some((SQUARECAP, SQUARECAP)),
            11 => vm = Some((NORMAL, SQUARECAP)),
            7 | 12 => {
                let bit = if idx == 7 { BBOX } else { CLIPMASK };
                let v = if objc - i < 2 {
                    bit
                } else {
                    i += 1;
                    let c = arg(objv, i)
                        .bytes()
                        .next()
                        .unwrap_or(0)
                        .to_ascii_lowercase();
                    if c == b'y' || c == b't' {
                        bit
                    } else {
                        NORMAL
                    }
                };
                vm = Some((v, bit));
            }
            _ => {}
        }
        if let Some((v, m)) = vm {
            set_style(cx, v, m);
        }
        i += 1;
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ element

fn element(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    if objc == 3 && arg(objv, 2) == "deselect" {
        return deselect(cx, objv);
    }
    let nidx = pea(cx, objv, Some(7), ALL_TYPES)?;
    if objc < nidx + 1 {
        return err(wrong_args(objv, 1, "option ?arg ...?"));
    }
    let opt = arg(objv, nidx);
    if opt == "type" {
        const ETYPES: [&str; 7] = [
            "Label",
            "Polygon",
            "Bezier Curve",
            "Object Instance",
            "Path",
            "Arc",
            "Graphic",
        ];
        let mut v = Vec::new();
        for el in sel_elems(cx) {
            let i = match el.kind {
                Kind::Label(_) => 0,
                Kind::Polygon(_) => 1,
                Kind::Spline(_) => 2,
                Kind::Instance(_) => 3,
                Kind::Path(_) => 4,
                Kind::Arc(_) => 5,
                Kind::Graphic(_) => 6,
            };
            v.push(ETYPES[i].to_string());
        }
        if v.len() == 1 {
            return ok(v.into_iter().next().unwrap_or_default());
        }
        return cx.done(objv, Some(format_list(&v)));
    } else if opt == "handle" {
        let hs = cx.e.selected_handles();
        return cx.done(objv, Some(select_to_list(&hs)));
    }
    let sub = [
        "delete",
        "copy",
        "flip",
        "rotate",
        "edit",
        "select",
        "snap",
        "move",
        "color",
        "parameters",
        "raise",
        "lower",
        "exchange",
        "hide",
        "show",
        "handle",
        "deselect",
    ];
    if let Ok(idx) = get_index(opt, &sub, "option", false) {
        let nv: Vec<String> = objv.get(nidx..).map(|s| s.to_vec()).unwrap_or_default();
        let nobjc = nv.len();
        return match idx {
            0 => delete(cx, &nv),
            1 => copy(cx, &nv),
            2 => flip(cx, &nv),
            3 => rotate(cx, &nv),
            4 => edit(cx, &nv),
            9 => parameter(cx, &nv),
            13 => {
                for i in cx.e.sel.clone() {
                    if let Some(e) = cx.e.top_part_mut(i) {
                        e.flags |= DRAW_HIDE;
                    }
                }
                Ok(None)
            }
            14 => {
                let idxs: Vec<usize> = if nobjc == 2 {
                    if arg(&nv, 1) == "all" {
                        (0..cx
                            .e
                            .top_obj()
                            .and_then(|o| cx.e.doc.obj(o))
                            .map(|o| o.parts.len())
                            .unwrap_or(0))
                            .collect()
                    } else {
                        Vec::new()
                    }
                } else {
                    cx.e.sel.clone()
                };
                for i in idxs {
                    if let Some(e) = cx.e.top_part_mut(i) {
                        e.flags &= !DRAW_HIDE;
                    }
                }
                Ok(None)
            }
            5 => {
                if nobjc == 2 {
                    let a = arg(&nv, 1);
                    if a.starts_with("hide") {
                        for i in cx.e.sel.clone() {
                            if let Some(e) = cx.e.top_part_mut(i) {
                                e.flags |= SELECT_HIDE;
                            }
                        }
                    } else if a.starts_with("allow") {
                        let n =
                            cx.e.top_obj()
                                .and_then(|o| cx.e.doc.obj(o))
                                .map(|o| o.parts.len())
                                .unwrap_or(0);
                        for i in 0..n {
                            if let Some(e) = cx.e.top_part_mut(i) {
                                e.flags &= !SELECT_HIDE;
                            }
                        }
                    } else {
                        return err("Select options are \"hide\" and \"allow\"");
                    }
                    Ok(None)
                } else if nidx == 1 {
                    select(cx, &nv)
                } else {
                    Ok(None)
                }
            }
            16 => {
                cx.e.unselect_all();
                Ok(None)
            }
            8 => color(cx, &nv),
            6 | 12 => {
                // the "Snap" and "Exchange" key functions, on the selection
                let name = if idx == 6 { "Snap" } else { "Exchange" };
                with_ev!(cx, |e, ev| e.function(name, -1, ev));
                Ok(None)
            }
            11 | 10 => {
                let all = nobjc == 2 && arg(&nv, 1) == "all";
                if nobjc == 2 && !all {
                    return Ok(None);
                }
                cx.e.atomic("Reorder", Undo::Record, |e| {
                    match (idx, all) {
                        (10, true) => e.restack_selection(true),
                        (10, false) => e.raise_selection(),
                        (_, true) => e.restack_selection(false),
                        _ => e.lower_selection(),
                    }
                    Ok(())
                })
                .map_err(Some)?;
                Ok(None)
            }
            7 => move_cmd(cx, &nv),
            _ => Ok(None),
        };
    }
    // Dispatch to the element-type commands for the selected types.
    let nv: Vec<String> = objv
        .get(nidx.saturating_sub(1)..)
        .map(|s| s.to_vec())
        .unwrap_or_default();
    let mut flags = 0u16;
    for k in 0..cx.e.sel.len() {
        flags |= cx.e.sel_type(k);
    }
    let mut result: Res = Ok(None);
    for (bit, h) in [
        (LABEL, label as Handler),
        (POLYGON, polygon),
        (OBJINST, instance),
        (SPLINE, spline),
        (PATH, path),
        (ARC, arc),
        (GRAPHIC, graphic),
    ] {
        if flags & bit != 0 {
            result = h(cx, &nv);
            if result.is_err() && bit != ARC && bit != GRAPHIC {
                return result;
            }
        }
    }
    result
}

// ------------------------------------------------------------------ label

const PIN_NAMES: [&str; 7] = [
    "normal", "text", "local", "pin", "global", "info", "netlist",
];
const PIN_TYPES: [u8; 7] = [0, 0, LOCAL, LOCAL, GLOBAL, INFO, INFO];

fn getanchoring(cx: &mut Cx, bitfield: u16) -> String {
    let fmt = |a: u16| -> String {
        if bitfield & RIGHT != 0 {
            (if a & RIGHT != 0 {
                "right"
            } else if a & NOTLEFT != 0 {
                "center"
            } else {
                "left"
            })
            .into()
        } else if bitfield & TOP != 0 {
            (if a & TOP != 0 {
                "top"
            } else if a & NOTBOTTOM != 0 {
                "middle"
            } else {
                "bottom"
            })
            .into()
        } else if bitfield & JUSTIFYRIGHT != 0 {
            (if a & JUSTIFYRIGHT != 0 {
                "right"
            } else if a & TEXTCENTERED != 0 {
                "center"
            } else if a & JUSTIFYBOTH != 0 {
                "both"
            } else {
                "left"
            })
            .into()
        } else {
            (if a & bitfield != 0 { "true" } else { "false" }).into()
        }
    };
    if cx.e.sel.is_empty() {
        return fmt(cx.e.settings.anchor);
    }
    let mut r = String::new();
    for el in sel_elems(cx) {
        if let Kind::Label(l) = &el.kind {
            if bitfield == PINVISIBLE && l.pin == 0 {
                continue;
            }
            append_element(&mut r, &fmt(l.anchor));
        }
    }
    r
}

fn selected_labels(cx: &mut Cx) -> Vec<Label> {
    sel_elems(cx)
        .into_iter()
        .filter_map(|e| e.as_label().cloned())
        .collect()
}

fn label(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let mut nidx = pea(cx, objv, Some(4), LABEL)?;
    let sub = [
        "make",
        "type",
        "insert",
        "anchor",
        "justify",
        "flipinvariant",
        "visible",
        "font",
        "scale",
        "encoding",
        "style",
        "family",
        "substring",
        "text",
        "latex",
        "list",
        "replace",
        "position",
    ];
    let idx = get_index(arg(objv, nidx), &sub, "option", false).map_err(Some)?;
    let nosel = cx.e.sel.is_empty() && nidx == 1;
    let mut result: Option<String> = None;
    match idx {
        0 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                let mut pin = 0u8;
                if objc != 2 {
                    match get_index(arg(objv, 2), &PIN_NAMES, "pin type", false) {
                        Ok(i) => {
                            nidx += 1;
                            pin = PIN_TYPES[i];
                        }
                        Err(m) => {
                            if objc == 3 {
                                return err(m);
                            }
                        }
                    }
                }
                if objc != 4 && objc != 5 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let parts = get_xcstring(arg(objv, nidx + 1), &cx.e.doc).map_err(Some)?;
                if parts.is_empty() {
                    result = Some("Empty string.  No element created.".into());
                } else {
                    if objc - nidx <= 2 {
                        return err(wrong_args(objv, 3, "<text> {position}"));
                    }
                    let pos = get_position(arg(objv, nidx + 2), cx.e.cursor).map_err(Some)?;
                    let el = cx.e.new_label(parts, pin, pos);
                    let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
                    result = Some(handle_str(h));
                }
            } else if nidx == 2 {
                return err("\"label <handle> make\" is illegal");
            } else {
                return err("No selections allowed");
            }
        }
        8 => {
            let textmode = cx.e.eventmode == TEXT_MODE || cx.e.eventmode == ETEXT_MODE;
            if objc - nidx == 1 {
                if nosel && !textmode {
                    result = Some(fmt_f32(cx.e.settings.textscale));
                } else {
                    let s = selected_labels(cx)
                        .first()
                        .map(|l| l.scale)
                        .unwrap_or(cx.e.settings.textscale);
                    result = Some(fmt_f32(s));
                }
            } else if objc - nidx >= 2 {
                let v = get_double(arg(objv, nidx + 1)).map_err(Some)?;
                if v <= 0.0 {
                    return err("Illegal scale value");
                }
                if nosel && !textmode {
                    cx.e.settings.textscale = v as f32;
                } else {
                    cx.e.atomic("Rescale", Undo::Record, |e| {
                        e.set_text_scale(v as f32);
                        Ok(())
                    })
                    .map_err(Some)?;
                }
            }
        }
        7 => {
            if objc - nidx == 1 {
                let f =
                    cx.e.doc
                        .fonts
                        .get(cx.e.settings.psfont)
                        .map(|f| f.psname.clone())
                        .unwrap_or_default();
                result = Some(f);
            } else {
                let name = arg(objv, nidx + 1);
                let i =
                    cx.e.doc
                        .fonts
                        .iter()
                        .position(|f| f.psname == name)
                        .unwrap_or(cx.e.doc.fonts.len());
                cx.e.set_font(i);
            }
        }
        11 => {
            if objc - nidx == 2 && arg(objv, nidx + 1).starts_with("-all") {
                let mut r = String::new();
                let mut last: Option<String> = None;
                for f in cx.e.doc.fonts.iter() {
                    if last.as_deref() != Some(f.family.as_str()) {
                        append_element(&mut r, &f.family);
                    }
                    last = Some(f.family.clone());
                }
                result = Some(r);
            } else if objc - nidx == 1 {
                result = Some(
                    cx.e.doc
                        .fonts
                        .get(cx.e.settings.psfont)
                        .map(|f| f.family.clone())
                        .unwrap_or_default(),
                );
            } else {
                let name = arg(objv, nidx + 1);
                let i =
                    cx.e.doc
                        .fonts
                        .iter()
                        .position(|f| f.family == name)
                        .unwrap_or(cx.e.doc.fonts.len());
                // `setfont`: past the last font moves to the next family, as in C
                let i = i16::try_from(i).unwrap_or(i16::MAX);
                set_font_change(cx, rxc_engine::text::FontChange::Family(i))?;
            }
        }
        9 => {
            const ENC: [&str; 9] = [
                "Standard",
                "special",
                "ISOLatin1",
                "ISOLatin2",
                "ISOLatin3",
                "ISOLatin4",
                "ISOLatin5",
                "ISOLatin6",
                "ISO8859-5",
            ];
            if objc - nidx == 1 {
                let fl =
                    cx.e.doc
                        .fonts
                        .get(cx.e.settings.psfont)
                        .map(|f| f.flags)
                        .unwrap_or(0);
                result = Some(
                    ENC.get(((fl & 0xf80) >> 7) as usize)
                        .copied()
                        .unwrap_or("")
                        .to_string(),
                );
            } else {
                let i = get_index(arg(objv, nidx + 1), &ENC, "encodings", false).map_err(Some)?;
                set_font_change(cx, rxc_engine::text::FontChange::Encoding(i as i16))?;
            }
        }
        10 => {
            const STY: [&str; 4] = ["normal", "bold", "italic", "bolditalic"];
            if objc - nidx == 1 {
                let fl =
                    cx.e.doc
                        .fonts
                        .get(cx.e.settings.psfont)
                        .map(|f| f.flags)
                        .unwrap_or(0);
                result = Some(
                    STY.get((fl & 3) as usize)
                        .copied()
                        .unwrap_or("")
                        .to_string(),
                );
            } else {
                let i = get_index(arg(objv, nidx + 1), &STY, "styles", false).map_err(Some)?;
                set_font_change(cx, rxc_engine::text::FontChange::Style(i as i16))?;
            }
        }
        1 => {
            if nosel {
                return err("Must have a label selection.");
            }
            if objc == nidx + 1 {
                let mut r = String::new();
                for l in selected_labels(cx) {
                    if let Some(k) = PIN_TYPES.iter().position(|&t| t == l.pin) {
                        append_element(&mut r, PIN_NAMES[k]);
                    }
                }
                result = Some(r);
            } else {
                let i =
                    get_index(arg(objv, nidx + 1), &PIN_NAMES, "pin types", false).map_err(Some)?;
                for s in cx.e.sel.clone() {
                    if let Some(e) = cx.e.top_part_mut(s) {
                        if let Kind::Label(l) = &mut e.kind {
                            l.pin = PIN_TYPES[i];
                            e.color = match l.pin {
                                LOCAL => LOCALPINCOLOR,
                                GLOBAL => GLOBALPINCOLOR,
                                INFO => INFOLABELCOLOR,
                                _ => DEFAULTCOLOR,
                            };
                        }
                    }
                }
            }
        }
        2 => {
            if nidx != 1 {
                return err("Insertion into handle or selection not supported (yet)");
            }
            // (the answer to an open special-character chooser comes in its mode)
            let answer = cx.e.special_pending().is_some() && arg(objv, nidx + 1) == "special";
            if cx.e.eventmode != TEXT_MODE && cx.e.eventmode != ETEXT_MODE && !answer {
                return err("Must be in edit mode to insert into label.");
            }
            if objc <= nidx + 1 {
                return err(wrong_args(objv, 2, "insert_type"));
            }
            label_insert(cx, objv, nidx)?;
        }
        12 => {
            let labels = cx.e.sel.len() == 1 && cx.e.sel_type(0) == LABEL;
            result = Some(if labels { "0 0".into() } else { String::new() });
        }
        6 | 5 | 14 => {
            let bit = match idx {
                6 => PINVISIBLE,
                5 => FLIPINV,
                _ => LATEXLABEL,
            };
            if objc == nidx + 1 {
                result = Some(getanchoring(cx, bit));
            } else {
                let v = get_bool(arg(objv, nidx + 1)).map_err(Some)?;
                cx.e.set_anchoring(bit, if v { bit } else { 0 });
            }
        }
        4 => {
            if objc == nidx + 1 {
                result = Some(getanchoring(cx, JUSTIFYRIGHT | JUSTIFYBOTH | TEXTCENTERED));
            } else {
                let i = get_index(
                    arg(objv, nidx + 1),
                    &["left", "center", "right", "both"],
                    "justification",
                    false,
                )
                .map_err(Some)?;
                let v = [NORMAL, TEXTCENTERED, JUSTIFYRIGHT, JUSTIFYBOTH][i];
                cx.e.set_anchoring(JUSTIFYRIGHT | JUSTIFYBOTH | TEXTCENTERED, v);
                cx.e.refresh();
            }
        }
        3 => {
            if objc == nidx + 1 {
                let a = getanchoring(cx, RIGHT | NOTLEFT);
                let b = getanchoring(cx, TOP | NOTBOTTOM);
                let r = if a.is_empty() || b.is_empty() {
                    format!("{a}{b}")
                } else {
                    format!("{a} {b}")
                };
                result = Some(r);
            } else {
                let i = get_index(
                    arg(objv, nidx + 1),
                    &["left", "center", "right", "top", "middle", "bottom"],
                    "anchoring",
                    false,
                )
                .map_err(Some)?;
                let v = [
                    NORMAL,
                    NOTLEFT,
                    NOTLEFT | RIGHT,
                    NOTBOTTOM | TOP,
                    NOTBOTTOM,
                    NORMAL,
                ][i];
                let field = if i < 3 {
                    RIGHT | NOTLEFT
                } else {
                    TOP | NOTBOTTOM
                };
                cx.e.set_anchoring(field, v);
                cx.e.refresh();
            }
        }
        13 => {
            if nosel {
                return err("Must have a label selection.");
            }
            if objc == nidx + 1 {
                let labels = selected_labels(cx);
                let params =
                    cx.e.top_obj()
                        .and_then(|o| cx.e.doc.obj(o))
                        .map(|o| o.params.clone())
                        .unwrap_or_default();
                let inst = cx.e.top_instance();
                let mut v = Vec::new();
                for l in labels {
                    let ctx = ParamCtx {
                        objparams: &params,
                        inst: inst.as_ref(),
                    };
                    let t = with_ev!(cx, |_e, ev| rxc_model::params::textprint(
                        &l.string, &ctx, ev
                    ));
                    v.push(String::from_utf8_lossy(&t).into_owned());
                }
                result = Some(format_list(&v));
            }
        }
        15 => {
            if nosel {
                return err("Must have a label selection.");
            }
            if objc == nidx + 1 {
                let v: Vec<String> = selected_labels(cx)
                    .iter()
                    .map(|l| string_parts(&l.string, &cx.e.doc))
                    .collect();
                result = Some(format_list(&v));
            }
        }
        16 => {
            if nosel {
                return err("Must have a label selection.");
            }
            if objc == nidx + 2 {
                let parts = get_xcstring(arg(objv, nidx + 1), &cx.e.doc).map_err(Some)?;
                cx.e.atomic("Edit", Undo::Record, |e| {
                    for s in e.sel.clone() {
                        if let Some(Kind::Label(l)) = e.top_part_mut(s).map(|x| &mut x.kind) {
                            l.string = parts.clone();
                        }
                    }
                    Ok(())
                })
                .map_err(Some)?;
                cx.e.refresh();
            }
        }
        _ => {
            if nosel {
                return err("Must have a label selection.");
            }
            if objc == nidx + 1 {
                let v: Vec<String> = selected_labels(cx)
                    .iter()
                    .map(|l| pair(l.position))
                    .collect();
                result = Some(format_list(&v));
            } else if objc == nidx + 2 {
                if cx.e.sel.len() != 1 || cx.e.sel_type(0) != LABEL {
                    return err("Must have exactly one selected label");
                }
                let p = get_position(arg(objv, nidx + 1), cx.e.cursor).map_err(Some)?;
                let s = cx.e.sel.first().copied().unwrap_or(0);
                if let Some(Kind::Label(l)) = cx.e.top_part_mut(s).map(|x| &mut x.kind) {
                    l.position = p;
                }
            }
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ polygon / spline / arc / path

fn points_list(pts: &[Point]) -> String {
    format_list(&pts.iter().map(|p| pair(*p)).collect::<Vec<_>>())
}

fn polygon(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(255), POLYGON)?;
    let idx = get_index(
        arg(objv, nidx),
        &["make", "border", "fill", "points", "number"],
        "option",
        false,
    )
    .map_err(Some)?;
    let result: Option<String>;
    match idx {
        0 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                if objc < 5 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let is_box = arg(objv, 2) == "box";
                let npoints: i64 = if is_box {
                    let n = objc as i64 - 3;
                    if n != 4 && n != 2 {
                        return err("Box must have 2 or 4 points");
                    }
                    n
                } else {
                    get_int(arg(objv, 2)).map_err(Some)? as i64
                };
                if objc as i64 != npoints + 3 {
                    return err(wrong_args(objv, 1, "N {x1 y1}...{xN yN}"));
                }
                let mut pts = Vec::new();
                for j in 0..npoints as usize {
                    pts.push(get_position(arg(objv, 3 + j), cx.e.cursor).unwrap_or_default());
                }
                if is_box && pts.len() == 2 {
                    let (a, b) = (pts[0], pts[1]);
                    pts = vec![a, Point::new(b.x, a.y), b, Point::new(a.x, b.y)];
                }
                let mut el = cx.e.new_polygon(pts);
                if !is_box {
                    if let Kind::Polygon(p) = &mut el.kind {
                        p.style |= UNCLOSED;
                    }
                }
                let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
                result = Some(handle_str(h));
            } else if nidx == 2 {
                return err("\"polygon <handle> make\" is illegal");
            } else {
                return err("No selections allowed");
            }
        }
        1 | 2 => {
            let nv: Vec<String> = objv.get(nidx..).map(|s| s.to_vec()).unwrap_or_default();
            let r = if idx == 1 {
                border(cx, &nv)
            } else {
                fill(cx, &nv)
            };
            result = Some(match r {
                Ok(v) | Err(v) => v.unwrap_or_default(),
            });
        }
        4 => {
            if cx.e.sel.len() != 1 {
                return err("Must have exactly one selection to query points");
            }
            let Some(Kind::Polygon(p)) = sel_elems(cx).into_iter().next().map(|e| e.kind) else {
                return err("Selected element is not a polygon");
            };
            if objc - nidx == 1 {
                result = Some(p.points.len().to_string());
            } else {
                return err("Cannot change number of points.\n");
            }
        }
        _ => {
            if cx.e.sel.len() != 1 {
                return err("Must have exactly one selection to query or manipulate points");
            }
            let Some(Kind::Polygon(p)) = sel_elems(cx).into_iter().next().map(|e| e.kind) else {
                return err("Selected element is not a polygon");
            };
            if objc - nidx == 1 {
                result = Some(points_list(&p.points));
            } else if objc - nidx == 2 {
                let n = get_int(arg(objv, 2)).map_err(Some)?;
                match usize::try_from(n).ok().and_then(|i| p.points.get(i)) {
                    Some(q) => result = Some(pair(*q)),
                    None => return err("Point number out of range"),
                }
            } else {
                return err("Individual point setting unimplemented\n");
            }
        }
    }
    cx.done(objv, result)
}

fn spline(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(5), SPLINE)?;
    let idx = get_index(
        arg(objv, nidx),
        &["make", "border", "fill", "points"],
        "option",
        false,
    )
    .map_err(Some)?;
    let mut result = None;
    match idx {
        0 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                if objc != 6 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let mut c = [Point::default(); 4];
                for (j, slot) in c.iter_mut().enumerate() {
                    if let Ok(p) = get_position(arg(objv, 2 + j), cx.e.cursor) {
                        *slot = p;
                    }
                }
                let el = cx.e.new_spline(c);
                let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
                result = Some(handle_str(h));
            } else if cx.e.sel.len() == 1 {
                if cx.e.sel_type(0) == POLYGON {
                    // converttocurve: a spline through the polygon's end points
                    let Some(Kind::Polygon(p)) = sel_elems(cx).into_iter().next().map(|e| e.kind)
                    else {
                        return err("\"spline make\": must have a polygon selected");
                    };
                    let a = p.points.first().copied().unwrap_or_default();
                    let b = p.points.last().copied().unwrap_or_default();
                    let third = |t: i32| {
                        Point::new(
                            (a.x as i32 + (b.x as i32 - a.x as i32) * t / 3) as i16,
                            (a.y as i32 + (b.y as i32 - a.y as i32) * t / 3) as i16,
                        )
                    };
                    let el = cx.e.new_spline([a, third(1), third(2), b]);
                    let r = with_ev!(cx, |e, ev| e.atomic("Spline", Undo::Record, |e| {
                        e.delete_selection(ev);
                        e.add_to_top(el, ev)
                    }));
                    r.map_err(Some)?;
                } else {
                    return err("\"spline make\": must have a polygon selected");
                }
            } else if nidx == 2 {
                return err("\"spline <handle> make\" is illegal");
            } else {
                return err("No selections allowed except single polygon");
            }
        }
        1 | 2 => {
            let nv: Vec<String> = objv.get(nidx..).map(|s| s.to_vec()).unwrap_or_default();
            let r = if idx == 1 {
                border(cx, &nv)
            } else {
                fill(cx, &nv)
            };
            result = Some(match r {
                Ok(v) | Err(v) => v.unwrap_or_default(),
            });
        }
        _ => {
            if cx.e.sel.len() != 1 {
                return err("Must have exactly one selection to query or manipulate points");
            }
            let Some(Kind::Spline(s)) = sel_elems(cx).into_iter().next().map(|e| e.kind) else {
                return err("Selected element is not a spline");
            };
            if objc - nidx == 1 {
                result = Some(points_list(&s.ctrl));
            } else if objc - nidx == 2 {
                let n = get_int(arg(objv, objc - nidx + 1)).map_err(Some)?;
                match usize::try_from(n).ok().and_then(|i| s.ctrl.get(i)) {
                    Some(q) => result = Some(pair(*q)),
                    None => return err("Point number out of range"),
                }
            } else {
                return err("Individual control point setting unimplemented\n");
            }
        }
    }
    cx.done(objv, result)
}

fn arc(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(7), ARC)?;
    let idx = get_index(
        arg(objv, nidx),
        &[
            "make", "border", "fill", "radius", "minor", "angle", "position",
        ],
        "option",
        false,
    )
    .map_err(Some)?;
    let mut result = None;
    match idx {
        0 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                if !(4..=7).contains(&objc) {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let c = get_position(arg(objv, 2), cx.e.cursor).map_err(Some)?;
                let r = get_int(arg(objv, 3)).map_err(Some)?;
                let mut el = cx.e.new_arc(r as i16, c);
                if let Kind::Arc(a) = &mut el.kind {
                    let d = |s: &str| get_double(s).ok().map(|v| v as f32);
                    match objc {
                        6 => {
                            if let Some(v) = d(arg(objv, 4)) {
                                a.angle1 = v;
                            }
                            if let Some(v) = d(arg(objv, 5)) {
                                a.angle2 = v;
                            }
                        }
                        7 => {
                            if let Some(v) = d(arg(objv, 5)) {
                                a.angle1 = v;
                            }
                            if let Some(v) = d(arg(objv, 6)) {
                                a.angle2 = v;
                            }
                            if let Ok(v) = get_int(arg(objv, 4)) {
                                a.yaxis = v as i16;
                            }
                        }
                        5 => {
                            if let Ok(v) = get_int(arg(objv, 4)) {
                                a.yaxis = v as i16;
                            }
                        }
                        _ => {}
                    }
                    if objc >= 6 {
                        if a.angle2 < a.angle1 {
                            let tmp = a.angle2 as i32;
                            a.angle2 = a.angle1;
                            a.angle1 = tmp as f32;
                        }
                        if a.angle1 == a.angle2 {
                            a.angle2 = a.angle1 + 360.0;
                        }
                        if a.angle1 >= 360.0 {
                            a.angle1 -= 360.0;
                            a.angle2 -= 360.0;
                        } else if a.angle2 <= 0.0 {
                            a.angle1 += 360.0;
                            a.angle2 += 360.0;
                        }
                    }
                    if objc >= 5 {
                        a.calc();
                    }
                }
                let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
                result = Some(handle_str(h));
            } else if nidx == 2 {
                return err("\"arc <handle> make\" is illegal");
            } else {
                return err("No selections allowed");
            }
        }
        1 | 2 => {
            let nv: Vec<String> = objv.get(nidx..).map(|s| s.to_vec()).unwrap_or_default();
            let r = if idx == 1 {
                border(cx, &nv)
            } else {
                fill(cx, &nv)
            };
            result = Some(match r {
                Ok(v) | Err(v) => v.unwrap_or_default(),
            });
        }
        _ => {
            if cx.e.sel.is_empty() && nidx == 1 {
                return err("Must have an arc selection.");
            }
            if objc == nidx + 1 {
                let mut v = Vec::new();
                for el in sel_elems(cx) {
                    if let Kind::Arc(a) = &el.kind {
                        v.push(match idx {
                            3 => a.radius.to_string(),
                            4 => a.yaxis.to_string(),
                            5 => format!("{} {}", fmt_f32(a.angle1), fmt_f32(a.angle2)),
                            _ => pair(a.position),
                        });
                    }
                }
                result = Some(format_list(&v));
            }
        }
    }
    cx.done(objv, result)
}

fn path(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(5), PATH)?;
    let idx = get_index(
        arg(objv, nidx),
        &[
            "join", "make", "border", "fill", "point", "unjoin", "points",
        ],
        "option",
        false,
    )
    .map_err(Some)?;
    let mut result = None;
    match idx {
        0 | 1 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                let nv: Vec<String> = objv.get(1..).map(|s| s.to_vec()).unwrap_or_default();
                parse_element_args(cx.e, &nv, None, POLYGON | ARC | SPLINE | PATH).map_err(Some)?;
            } else if nidx == 2 {
                return err("\"path <handle> make\" is illegal");
            }
            with_ev!(cx, |e, ev| e
                .atomic("Join", Undo::Record, |e| Ok(e.join_selection(ev))))
            .map_err(Some)?;
            let last = cx.e.top_obj().map(|o| {
                let n = cx.e.doc.obj(o).map(|x| x.parts.len()).unwrap_or(0);
                cx.e.handle_of(o, n.saturating_sub(1))
            });
            result = Some(
                last.flatten()
                    .map(handle_str)
                    .unwrap_or_else(|| "H00000000".into()),
            );
        }
        2 | 3 => {
            let nv: Vec<String> = objv.get(nidx..).map(|s| s.to_vec()).unwrap_or_default();
            let r = if idx == 2 {
                border(cx, &nv)
            } else {
                fill(cx, &nv)
            };
            result = Some(match r {
                Ok(v) | Err(v) => v.unwrap_or_default(),
            });
        }
        4 => return err("Unimplemented function."),
        5 => {
            with_ev!(cx, |e, ev| e.atomic("Unjoin", Undo::Record, |e| {
                e.unjoin_selection(ev);
                Ok(())
            }))
            .map_err(Some)?;
        }
        _ => {
            if cx.e.sel.len() != 1 {
                return err("Must have exactly one selection to query parts");
            }
            let Some(Kind::Path(p)) = sel_elems(cx).into_iter().next().map(|e| e.kind) else {
                return err("Selected element is not a path");
            };
            let mut v = Vec::new();
            for q in &p.parts {
                let mut l = Vec::new();
                match &q.kind {
                    Kind::Polygon(pp) => {
                        l.push("polygon".to_string());
                        l.extend(pp.points.iter().map(|x| pair(*x)));
                    }
                    Kind::Spline(s) => {
                        l.push("spline".to_string());
                        l.extend(s.ctrl.iter().map(|x| pair(*x)));
                    }
                    _ => {}
                }
                v.push(format_list(&l));
            }
            result = Some(format_list(&v));
            let _ = objc;
        }
    }
    cx.done(objv, result)
}

/// `label insert <type> [<arg>]` (the InsertIdx branch of `xctcl_label`).
// Ported from xcircuit src/tclxcircuit.c (xctcl_label)
fn label_insert(cx: &mut Cx, objv: &[String], nidx: usize) -> Result<(), Option<String>> {
    use rxc_engine::text::TextKey;
    let objc = objv.len();
    let idx2 = get_index(
        arg(objv, nidx + 1),
        &[
            "text",
            "subscript",
            "superscript",
            "normalscript",
            "underline",
            "overline",
            "noline",
            "stop",
            "forward",
            "backward",
            "halfspace",
            "quarterspace",
            "return",
            "name",
            "scale",
            "color",
            "margin",
            "kern",
            "parameter",
            "special",
        ],
        "insertions",
        false,
    )
    .map_err(Some)?;
    let rest = objc - nidx;
    let a = arg(objv, nidx + 2).to_string();
    let key = |k: TextKey, cx: &mut Cx| {
        with_ev!(cx, |e, ev| e.labeltext(k, ev));
    };
    let simple = [
        StringPart::Subscript,
        StringPart::Superscript,
        StringPart::NormalScript,
        StringPart::Underline,
        StringPart::Overline,
        StringPart::NoLine,
        StringPart::TabStop,
        StringPart::TabForward,
        StringPart::TabBackward,
        StringPart::HalfSpace,
        StringPart::QtrSpace,
        StringPart::Return(0),
    ];
    if (1..=12).contains(&idx2) && rest == 2 {
        if let Some(p) = simple.get(idx2 - 1) {
            key(TextKey::Insert(p.clone()), cx);
        }
    } else if idx2 == 16 {
        let value = if rest == 3 {
            get_int(&a).map_err(Some)?
        } else {
            1
        };
        key(TextKey::Insert(StringPart::MarginStop(value)), cx);
    } else if idx2 == 18 && rest == 3 {
        key(TextKey::Insert(StringPart::ParamStart(a)), cx);
    } else if idx2 == 15 && rest == 3 {
        let c = get_color(cx, &a).map_err(Some)?;
        key(TextKey::Insert(StringPart::Color(c)), cx);
    } else if idx2 == 13 && rest == 3 {
        match cx.e.doc.fonts.iter().position(|f| f.psname == a) {
            None => return Err(Some("Invalid font name.".into())),
            Some(i) => key(TextKey::Insert(StringPart::Font(i as i32)), cx),
        }
    } else if idx2 == 14 && rest == 3 {
        let v = get_double(&a).map_err(Some)? as f32;
        key(TextKey::Insert(StringPart::Scale(v)), cx);
    } else if idx2 == 17 && rest == 3 {
        with_ev!(cx, |e, ev| e.insert_kern(&a, ev));
    } else if idx2 == 0 && rest == 3 {
        for &b in a.as_bytes() {
            if b == b'\n' {
                key(TextKey::Insert(StringPart::Return(0)), cx);
            } else {
                key(TextKey::Char(b), cx);
            }
        }
    } else if idx2 == 19 && rest == 2 {
        // dospecial(): opens the special-character chooser (Engine::special_pending)
        let at = cx.e.cursor;
        with_ev!(cx, |e, ev| e.dospecial(at, ev));
    } else if idx2 == 19 && rest == 3 {
        let v = get_int(&a).map_err(Some)?;
        if cx.e.special_pending().is_some() {
            // the answer to an open special-character chooser
            let c = (v > 0 && v < 256).then_some(v as u8);
            with_ev!(cx, |e, ev| e.special_char(c, ev));
        } else if v > 0 && v < 256 {
            key(TextKey::Char(v as u8), cx);
        }
    } else {
        return Err(Some(wrong_args(objv, 2, "insertion_type ?arg ...?")));
    }
    Ok(())
}

fn graphic(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(7), GRAPHIC)?;
    let idx = get_index(
        arg(objv, nidx),
        &["make", "scale", "position"],
        "option",
        false,
    )
    .map_err(Some)?;
    let mut result = None;
    match idx {
        0 => {
            if cx.e.sel.is_empty() && nidx == 1 {
                if objc != 5 && objc != 7 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                }
                let filename = arg(objv, 2).to_string();
                let ppt = get_position(arg(objv, 3), cx.e.cursor).map_err(Some)?;
                let scale = get_double(arg(objv, 4)).map_err(Some)? as f32;
                let r = if filename == "gradient" {
                    let (c1, c2) = if objc == 7 {
                        (
                            get_color(cx, arg(objv, 5)).map_err(Some)?,
                            get_color(cx, arg(objv, 6)).map_err(Some)?,
                        )
                    } else {
                        (0, 1)
                    };
                    with_ev!(cx, |e, ev| e.graphic_gradient(ppt, c1, c2, scale, ev))
                } else if objc != 5 {
                    return err(wrong_args(objv, 1, "option ?arg ...?"));
                } else {
                    with_ev!(cx, |e, ev| e.graphic_make(&filename, ppt, scale, ev))
                };
                match r {
                    Ok(h) => result = Some(handle_str(h)),
                    // new_graphic() failed: TCL_ERROR without a message
                    Err(_) => return Err(None),
                }
            } else if nidx == 2 {
                return err("\"graphic <handle> make\" is illegal");
            } else {
                return err("No selections allowed");
            }
        }
        _ => {
            if cx.e.sel.is_empty() && nidx == 1 {
                return err("Must have a graphic selection.");
            }
            if objc == nidx + 1 {
                let mut v = Vec::new();
                for el in sel_elems(cx) {
                    if let Kind::Graphic(g) = &el.kind {
                        v.push(if idx == 1 {
                            fmt_f32(g.scale)
                        } else {
                            pair(g.position)
                        });
                    }
                }
                result = Some(format_list(&v));
            } else if objc == nidx + 2 {
                let a = arg(objv, nidx + 1).to_string();
                let r = with_ev!(cx, |e, ev| e.atomic("Graphic", Undo::Record, |e| {
                    let scale = if idx == 1 { get_double(&a).ok() } else { None };
                    let pos = if idx == 2 {
                        get_position(&a, e.cursor).ok()
                    } else {
                        None
                    };
                    for s in e.sel.clone() {
                        if let Some(Kind::Graphic(g)) = e.top_part_mut(s).map(|x| &mut x.kind) {
                            if let Some(v) = scale {
                                g.scale = v as f32;
                            }
                            if let Some(p) = pos {
                                g.position = p;
                            }
                        }
                    }
                    e.calcbbox_top(ev);
                    Ok(())
                }));
                r.map_err(Some)?;
            }
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ instance

fn instance(cx: &mut Cx, objv: &[String]) -> Res {
    let objc = objv.len();
    let nidx = pea(cx, objv, Some(3), OBJINST)?;
    let idx = get_index(
        arg(objv, nidx),
        &[
            "make",
            "object",
            "scale",
            "center",
            "linewidth",
            "bbox",
            "netlist",
        ],
        "option",
        false,
    )
    .map_err(Some)?;
    let insts: Vec<Instance> = sel_elems(cx)
        .into_iter()
        .filter_map(|e| e.as_instance().cloned())
        .collect();
    let need = |v: Vec<String>| -> Res {
        if v.is_empty() {
            err("Error: no object instances selected")
        } else {
            Ok(Some(one_or_list(v)))
        }
    };
    let mut result = None;
    match idx {
        0 => {
            if !(cx.e.sel.is_empty() && nidx == 1) {
                return if nidx == 2 {
                    err("\"instance <handle> make\" is illegal")
                } else {
                    err("No selections allowed.")
                };
            }
            if objc != 3 && objc != 4 {
                return err(wrong_args(objv, 1, "option ?arg ...?"));
            }
            let name = arg(objv, 2);
            let Some((_, src)) = cx.e.name_to_object(name) else {
                return err(format!("no such object {name}"));
            };
            if objc == 3 {
                let pos = cx.e.snap(cx.e.cursor);
                let el = cx.e.new_instance(&src, pos);
                let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
                if let Some(o) = cx.e.top_obj() {
                    if let Some(i) = cx.e.index_of(o, h) {
                        cx.e.sel.push(i);
                    }
                }
                cx.e.eventmode = COPY_MODE;
                return cx.done(objv, None);
            }
            let pos = get_position(arg(objv, 3), cx.e.cursor).map_err(Some)?;
            let el = cx.e.new_instance(&src, pos);
            let h = with_ev!(cx, |e, ev| e.add_to_top(el, ev)).map_err(Some)?;
            result = Some(handle_str(h));
        }
        1 => {
            if objc - nidx == 1 {
                let v: Vec<String> = insts
                    .iter()
                    .map(|i| cx.e.doc.name(i.thisobject).to_string())
                    .collect();
                result = need(v)?;
            } else {
                let names: Vec<String> = if objc - nidx == 1 + cx.e.sel.len() {
                    objv.get(2..).map(|s| s.to_vec()).unwrap_or_default()
                } else if objc - nidx == 2 {
                    let l = list(arg(objv, nidx + 1)).map_err(Some)?;
                    if l.len() == 1 {
                        vec![arg(objv, nidx + 1).to_string(); cx.e.sel.len()]
                    } else if l.len() != cx.e.sel.len() {
                        return err(
                            "Error: list length does not matchthe number of selected elements.",
                        );
                    } else {
                        l
                    }
                } else {
                    Vec::new()
                };
                let r = with_ev!(cx, |e, ev| e.atomic("Exchange", Undo::Record, |e| {
                    for (k, s) in e.sel.clone().into_iter().enumerate() {
                        let Some(n) = names.get(k) else { break };
                        let Some((o, _)) = e.name_to_object(n) else {
                            return Err("Name is not a known object".to_string());
                        };
                        if let Some(Kind::Instance(i)) = e.top_part(s).map(|x| x.kind.clone()) {
                            let mut i = i;
                            i.thisobject = o;
                            rxc_text::bbox::calcbboxinst(&mut e.doc, &mut i, ev);
                            if let Some(x) = e.top_part_mut(s) {
                                x.kind = Kind::Instance(i);
                            }
                        }
                    }
                    Ok(())
                }));
                r.map_err(Some)?;
            }
        }
        2 => {
            if objc - nidx == 1 {
                result = need(insts.iter().map(|i| fmt_f32(i.scale)).collect())?;
            } else {
                let s = arg(objv, nidx + 1);
                match rxc_model::cfmt::scan_f(s.as_bytes()) {
                    Some(v) => {
                        cx.e.atomic("Rescale", Undo::Record, |e| e.set_instance_scale(v))
                            .map_err(Some)?
                    }
                    None => cx.e.wprintf("Illegal value"),
                }
            }
        }
        3 => {
            if objc - nidx == 1 {
                result = need(insts.iter().map(|i| pair(i.position)).collect())?;
            } else if objc - nidx == 2 && cx.e.sel.len() == 1 {
                let p = get_position(arg(objv, objc - 1), cx.e.cursor).map_err(Some)?;
                let s = cx.e.sel.first().copied().unwrap_or(0);
                if let Some(Kind::Instance(i)) = cx.e.top_part_mut(s).map(|x| &mut x.kind) {
                    i.position = p;
                }
            } else {
                return err("Usage: instance center {x y}; only oneinstance should be selected.");
            }
        }
        4 => {
            if objc - nidx == 1 {
                result = need(
                    insts
                        .iter()
                        .map(|i| {
                            if i.style & LINE_INVARIANT != 0 {
                                "scale_invariant"
                            } else {
                                "scale_variant"
                            }
                            .to_string()
                        })
                        .collect(),
                )?;
            } else if let Ok(k) = get_index(
                arg(objv, nidx + 1),
                &["scale_variant", "variant", "scale_invariant", "invariant"],
                "value",
                false,
            ) {
                for s in cx.e.sel.clone() {
                    if let Some(Kind::Instance(i)) = cx.e.top_part_mut(s).map(|x| &mut x.kind) {
                        if k < 2 {
                            i.style &= !LINE_INVARIANT;
                        } else {
                            i.style |= LINE_INVARIANT;
                        }
                    }
                }
            }
        }
        6 => {
            if objc - nidx == 1 {
                result = need(
                    insts
                        .iter()
                        .map(|i| {
                            if i.style & INST_NONETLIST != 0 {
                                "0"
                            } else {
                                "1"
                            }
                            .to_string()
                        })
                        .collect(),
                )?;
            } else if let Ok(v) = get_bool(arg(objv, nidx + 1)) {
                for s in cx.e.sel.clone() {
                    if let Some(Kind::Instance(i)) = cx.e.top_part_mut(s).map(|x| &mut x.kind) {
                        if v {
                            i.style &= !INST_NONETLIST;
                        } else {
                            i.style |= INST_NONETLIST;
                        }
                    }
                }
            }
        }
        _ => {
            if objc - nidx == 1 {
                result = need(
                    insts
                        .iter()
                        .map(|i| {
                            let b = i.bbox;
                            format!(
                                "{} {} {} {}",
                                b.lowerleft.x,
                                b.lowerleft.y,
                                b.lowerleft.x as i32 + b.width as i32,
                                b.lowerleft.y as i32 + b.height as i32
                            )
                        })
                        .collect(),
                )?;
            } else {
                with_ev!(cx, |e, ev| {
                    for s in e.sel.clone() {
                        if let Some(Kind::Instance(i)) = e.top_part(s).map(|x| x.kind.clone()) {
                            let mut i = i;
                            rxc_text::bbox::calcbboxvalues_inst(&mut e.doc, &mut i, ev);
                            if let Some(x) = e.top_part_mut(s) {
                                x.kind = Kind::Instance(i);
                            }
                        }
                    }
                });
            }
        }
    }
    cx.done(objv, result)
}

// ------------------------------------------------------------------ parameter

const PARAM_TYPES: [&str; 16] = [
    "numeric",
    "substring",
    "x position",
    "y position",
    "style",
    "anchoring",
    "start angle",
    "end angle",
    "radius",
    "minor axis",
    "rotation",
    "scale",
    "linewidth",
    "color",
    "expression",
    "position",
];
const PARAM_SELECT: [u16; 16] = [
    ALL_TYPES,
    LABEL,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | ARC | PATH,
    LABEL,
    ARC,
    ARC,
    ARC,
    ARC,
    LABEL | OBJINST,
    LABEL | OBJINST,
    POLYGON | SPLINE | ARC | PATH,
    ALL_TYPES,
    ALL_TYPES,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
];

/// `GetParameterValue`
fn param_value(
    cx: &mut Cx,
    objparams: &[OParam],
    ops: &OParam,
    verbatim: bool,
    inst: Option<&Instance>,
    passed: &[EParam],
) -> String {
    if verbatim {
        if let Some(ep) = passed.iter().find(|p| {
            p.flags & P_INDIRECT != 0 && matches!(&p.pdata, EParamData::RefKey(k) if *k == ops.key)
        }) {
            return ep.key.clone();
        }
    }
    match &ops.value {
        ParamValue::String(s) => string_parts(s, &cx.e.doc),
        ParamValue::Expr(x) => {
            if verbatim {
                x.clone()
            } else {
                let ctx = ParamCtx { objparams, inst };
                let r = with_ev!(cx, |_e, ev| rxc_model::params::evaluate_raw(&ctx, ops, ev));
                r.map(|(_, b)| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default()
            }
        }
        ParamValue::Int(i) => i.to_string(),
        ParamValue::Float(f) => fmt_f32(*f),
    }
}

fn parameter(cx: &mut Cx, objv: &[String]) -> Res {
    let nidx = pea(cx, objv, Some(4), ALL_TYPES)?;
    let mut objc = objv.len();
    let sub = [
        "allowed", "get", "type", "default", "set", "make", "replace", "forget", "delete",
    ];
    // thiselem: the first selected instance
    let mut thiselem: Option<(usize, Element)> = None;
    for k in 0..cx.e.sel.len() {
        if cx.e.sel_type(k) == OBJINST {
            let i = cx.e.sel.get(k).copied().unwrap_or(0);
            thiselem = cx.e.top_part(i).cloned().map(|e| (k, e));
            break;
        }
    }
    let idx = if objc < nidx + 1 || arg(objv, nidx).starts_with('-') {
        1
    } else {
        get_index(arg(objv, nidx), &sub, "option", false).map_err(Some)?
    };
    let mut refinst: Option<Instance> = cx.e.top_instance();
    let mut refobj = cx.e.top_obj();
    let (mut verbatim, mut indirection, mut forwarding) = (false, false, false);
    while arg(objv, objc.saturating_sub(1)).starts_with('-') {
        let o = arg(objv, objc - 1);
        if o.get(1..).is_some_and(|s| s.starts_with("forw")) {
            if matches!(idx, 4 | 1 | 2 | 5 | 8 | 7 | 3) {
                if let Some((
                    _,
                    Element {
                        kind: Kind::Instance(i),
                        ..
                    },
                )) = &thiselem
                {
                    refobj = Some(i.thisobject);
                    refinst = Some(i.clone());
                    thiselem = None;
                    forwarding = true;
                }
            }
        } else if o.get(1..).is_some_and(|s| s.starts_with("verb")) {
            verbatim = true;
        } else if o.get(1..).is_some_and(|s| s.starts_with("ind")) {
            indirection = true;
        }
        objc -= 1;
        if objc == 0 {
            return err("Must have a valid option");
        }
    }
    let Some(refobj) = refobj else {
        return err("No current object");
    };
    let objparams =
        cx.e.doc
            .obj(refobj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
    let inst_passed: Vec<EParam> = Vec::new();
    let find = |inst: &Option<Instance>, key: &str| -> Option<OParam> {
        match inst {
            Some(i) => find_param(i, &objparams, key).cloned(),
            None => objparams.iter().find(|p| p.key == key).cloned(),
        }
    };
    let mut result = None;
    match idx {
        0 => {
            let mut r = String::new();
            for (i, t) in PARAM_TYPES.iter().enumerate() {
                if thiselem
                    .as_ref()
                    .is_none_or(|(_, e)| PARAM_SELECT[i] & e.type_code() != 0)
                {
                    append_element(&mut r, t);
                }
            }
            if thiselem.is_none() {
                append_element(&mut r, "");
            }
            result = Some(r);
        }
        1 | 2 => {
            let tname = |o: &OParam| {
                PARAM_TYPES
                    .get(o.which as usize)
                    .copied()
                    .unwrap_or("")
                    .to_string()
            };
            let mut plist: Vec<String> = Vec::new();
            if objc == nidx + 2 {
                let key = arg(objv, nidx + 1);
                let ops = find(&refinst, key);
                let mut value = 0usize;
                if ops.is_none() {
                    value = get_index(key, &PARAM_TYPES, "parameter type", false)
                        .map_err(|_| Some("Must have a valid key or parameter type".to_string()))?;
                }
                match &thiselem {
                    None => {
                        if let Some(o) = ops {
                            plist.push(if idx == 1 {
                                param_value(
                                    cx,
                                    &objparams,
                                    &o,
                                    verbatim,
                                    refinst.as_ref(),
                                    &inst_passed,
                                )
                            } else {
                                tname(&o)
                            });
                        } else {
                            for p in objparams.clone() {
                                let Some(ip) = find(&refinst, &p.key) else {
                                    continue;
                                };
                                if ip.which as usize == value {
                                    let v = if idx == 1 {
                                        param_value(
                                            cx,
                                            &objparams,
                                            &ip,
                                            verbatim,
                                            refinst.as_ref(),
                                            &inst_passed,
                                        )
                                    } else {
                                        tname(&ip)
                                    };
                                    plist.push(format_list(&[ip.key.clone(), v]));
                                }
                            }
                        }
                    }
                    Some((_, el)) => {
                        for ep in el.passed.clone() {
                            let Some(ip) = find(&refinst, &ep.key) else {
                                continue;
                            };
                            if ip.which as usize == value {
                                plist.push(if idx == 1 {
                                    param_value(
                                        cx,
                                        &objparams,
                                        &ip,
                                        verbatim,
                                        refinst.as_ref(),
                                        &inst_passed,
                                    )
                                } else {
                                    tname(&ip)
                                });
                            }
                        }
                    }
                }
            } else {
                match &thiselem {
                    None => {
                        for p in objparams.clone() {
                            let v = if idx == 1 {
                                let ip = find(&refinst, &p.key).unwrap_or(p.clone());
                                param_value(
                                    cx,
                                    &objparams,
                                    &ip,
                                    verbatim,
                                    refinst.as_ref(),
                                    &inst_passed,
                                )
                            } else {
                                tname(&p)
                            };
                            plist.push(format_list(&[p.key.clone(), v]));
                        }
                    }
                    Some((_, el)) => {
                        for ep in el.passed.clone() {
                            let Some(ip) = find(&refinst, &ep.key) else {
                                continue;
                            };
                            let v = if idx == 1 {
                                param_value(
                                    cx,
                                    &objparams,
                                    &ip,
                                    verbatim,
                                    refinst.as_ref(),
                                    &inst_passed,
                                )
                            } else {
                                tname(&ip)
                            };
                            plist.push(format_list(&[ip.key.clone(), v]));
                        }
                    }
                }
            }
            result = Some(format_list(&plist));
        }
        3 => {
            if objc == nidx + 2 {
                let key = arg(objv, nidx + 1);
                match objparams.iter().find(|p| p.key == key).cloned() {
                    None => {
                        get_index(key, &PARAM_TYPES, "parameter type", false).map_err(|_| {
                            Some("Must have a valid key or parameter type".to_string())
                        })?;
                    }
                    Some(o) => {
                        let v = param_value(
                            cx,
                            &objparams,
                            &o,
                            verbatim,
                            refinst.as_ref(),
                            &inst_passed,
                        );
                        result = Some(format_list(&[v]));
                    }
                }
            } else if objc == nidx + 1 {
                let mut plist = Vec::new();
                for p in objparams.clone() {
                    let v =
                        param_value(cx, &objparams, &p, verbatim, refinst.as_ref(), &inst_passed);
                    plist.push(format_list(&[p.key.clone(), v]));
                }
                result = Some(format_list(&plist));
            } else {
                return err(wrong_args(objv, 1, "default <type|key> [<value>]"));
            }
        }
        4 => {
            if objc != nidx + 3 {
                return err(wrong_args(objv, 1, "set <key>"));
            }
            let key = arg(objv, nidx + 1).to_string();
            let val = arg(objv, nidx + 2).to_string();
            if indirection {
                return err("On top-level page:  no indirection possible!");
            }
            let targets: Vec<usize> = if cx.e.sel.is_empty() {
                Vec::new()
            } else {
                let start = thiselem.as_ref().map(|(k, _)| *k).unwrap_or(0);
                let mut t = vec![start];
                if forwarding {
                    for k in start + 1..cx.e.sel.len() {
                        if cx.e.sel_type(k) == OBJINST {
                            t.push(k);
                        }
                    }
                }
                t
            };
            if targets.is_empty() {
                let mut m = "Invalid key ".to_string();
                append_element(&mut m, &key);
                return err(m);
            }
            let nsel = cx.e.sel.len();
            for k in targets {
                let Some(&i) = cx.e.sel.get(k) else { continue };
                let Some(o) = cx.e.top_obj() else { continue };
                let Some(h) = cx.e.handle_of(o, i) else {
                    continue;
                };
                let Some(Kind::Instance(inst)) = cx.e.top_part(i).map(|x| x.kind.clone()) else {
                    return err(format!("Invalid key {}", format_list(&[key.as_str()])));
                };
                let defaults =
                    cx.e.doc
                        .obj(inst.thisobject)
                        .map(|o| o.params.clone())
                        .unwrap_or_default();
                let cur = inst
                    .params
                    .iter()
                    .find(|p| p.key == key)
                    .or_else(|| defaults.iter().find(|p| p.key == key))
                    .cloned();
                let Some(cur) = cur else {
                    if !forwarding || nsel <= 1 {
                        let mut m = "Invalid key ".to_string();
                        append_element(&mut m, &key);
                        return err(m);
                    }
                    continue;
                };
                let newv = match cur.value {
                    ParamValue::Float(_) => {
                        ParamValue::Float(get_double(&val).map_err(Some)? as f32)
                    }
                    ParamValue::Int(_) => ParamValue::Int(get_int(&val).map_err(Some)?),
                    ParamValue::Expr(_) => ParamValue::Expr(val.clone()),
                    ParamValue::String(_) => {
                        let mut s = get_xcstring(&val, &cx.e.doc).map_err(Some)?;
                        s.push(StringPart::ParamEnd);
                        ParamValue::String(s)
                    }
                };
                cx.e.set_instance_param(h, &key, newv).map_err(Some)?;
            }
        }
        5 => {
            if objc < nidx + 2 || objc > nidx + 4 {
                return err(wrong_args(objv, 1, "make <type> [<key>]"));
            }
            let value = get_index(arg(objv, nidx + 1), &PARAM_TYPES, "parameter type", false)
                .map_err(Some)?;
            let which = value as u8;
            if which == P_SUBSTRING && objc == nidx + 4 {
                let mut s = get_xcstring(arg(objv, nidx + 3), &cx.e.doc).map_err(Some)?;
                s.push(StringPart::ParamEnd);
                cx.e.make_object_param(
                    refobj,
                    arg(objv, nidx + 2),
                    P_SUBSTRING,
                    ParamValue::String(s),
                )
                .map_err(Some)?;
            } else if which == P_EXPRESSION && objc == nidx + 4 {
                cx.e.make_object_param(
                    refobj,
                    arg(objv, nidx + 2),
                    P_EXPRESSION,
                    ParamValue::Expr(arg(objv, nidx + 3).into()),
                )
                .map_err(Some)?;
            } else if which == P_SUBSTRING {
                // the selected text becomes the parameter (`startparam`, `stringparam`)
                let key = if objc == nidx + 3 {
                    arg(objv, nidx + 2).to_string()
                } else {
                    "substring".to_string()
                };
                let _ = with_ev!(cx, |e, ev| e.atomic(
                    "Parameter",
                    rxc_engine::Undo::Record,
                    |e| { Ok(e.stringparam(&key, ev)) }
                ));
            } else if (which == P_NUMERIC && objc == nidx + 4) || objc == nidx + 3 {
                let i = if which == P_NUMERIC { 3 } else { 2 };
                let key = arg(objv, nidx + i - 1).to_string();
                match get_double(arg(objv, nidx + i)) {
                    Ok(v) => {
                        cx.e.make_object_param(refobj, &key, which, ParamValue::Float(v as f32))
                            .map_err(Some)?
                    }
                    Err(_) => {
                        let src = arg(objv, nidx + i).to_string();
                        let (code, r) = with_ev!(cx, |_e, ev| ev.eval(&src));
                        if code != 0 {
                            return err("Bad result from expression!");
                        }
                        if get_double(&r).is_err() {
                            return err("Expression evaluates to non-numeric type!");
                        }
                        cx.e.make_object_param(refobj, &key, which, ParamValue::Expr(src))
                            .map_err(Some)?;
                    }
                }
            } else if objc == nidx + 4 && which != P_SUBSTRING && which != P_NUMERIC {
                // make <type> [<cycle>] <key>: parameterize the selected elements
                let mut done = false;
                if which == P_POSITION || which == P_POSITION_X || which == P_POSITION_Y {
                    if let Ok(c) = get_int(arg(objv, nidx + 2)) {
                        startparam(cx, which, None, c);
                        done = true;
                    }
                }
                if !done {
                    let key = arg(objv, nidx + 3).to_string();
                    startparam(cx, which, Some(&key), -1);
                }
            } else if which == P_SUBSTRING || which == P_NUMERIC || which == P_EXPRESSION {
                return err(wrong_args(
                    objv,
                    1,
                    "make substring|numeric|expression <key>",
                ));
            } else {
                // make <type>: parameterize the selected elements (`startparam`)
                startparam(cx, which, None, -1);
            }
        }
        6 => {
            if objc != nidx + 2 {
                return err(wrong_args(objv, 1, "replace <type>"));
            }
            get_index(arg(objv, nidx + 1), &PARAM_TYPES, "parameter type", false).map_err(Some)?;
        }
        _ => {
            if objc != nidx + 2 {
                return err(wrong_args(objv, 1, "forget <key>"));
            }
            cx.e.delete_object_param(refobj, arg(objv, nidx + 1))
                .map_err(Some)?;
        }
    }
    cx.done(objv, result)
}

/// `startparam(value, key)` for the numeric parameter types: parameterize the
/// selection (outside the normal mode, or with something selected), one undo step.
// Ported from xcircuit src/menucalls.c (startparam)
fn startparam(cx: &mut Cx, which: u8, key: Option<&str>, cycle: i32) {
    if cx.e.eventmode != rxc_engine::NORMAL_MODE || !cx.e.sel.is_empty() {
        let _ = with_ev!(cx, |e, ev| e.atomic(
            "Parameter",
            rxc_engine::Undo::Record,
            |e| { Ok(e.parameterize(which, key, cycle, ev)) }
        ));
    }
}

// ------------------------------------------------------------------ object

/// `ParseLibArguments`: (next, library index or -1, result for the bare form).
pub(crate) fn parse_lib_args(
    cx: &mut Cx,
    objv: &[String],
) -> Result<(i32, i32, Option<String>), String> {
    if objv.len() == 1 {
        let lib = cx.e.top_obj().and_then(|o| cx.e.is_library(o));
        return match lib {
            None => Err("No current library.".into()),
            Some(l) => Ok((-1, l as i32, Some((l + 1).to_string()))),
        };
    }
    let name = arg(objv, 1);
    if name == "directory" {
        return Ok((0, -1, None));
    }
    match get_int(name) {
        Ok(n) => {
            if n < 1 {
                Err("Illegal library number: zero or negative".into())
            } else if n as usize > cx.e.doc.libs.len() {
                Err("Illegal library number: library does not exist".into())
            } else {
                Ok((1, n - 1, None))
            }
        }
        Err(_) => match cx.e.library_by_name(name) {
            Some(l) => Ok((1, l as i32, None)),
            None => Ok((0, -1, None)),
        },
    }
}

fn object(cx: &mut Cx, objv: &[String]) -> Res {
    let mut objc = objv.len();
    let mut force = false;
    if arg(objv, objc.saturating_sub(1)).starts_with("-forc") {
        force = true;
        objc -= 1;
    }
    if objc < 2 {
        return err(wrong_args(objv, 0, "object [handle] <option> ..."));
    }
    let mut nidx = 0;
    let mut inst: Option<Instance> = None;
    let mut inst_ref = cx.e.top;
    if let Ok(h) = parse_handle(arg(objv, 1)) {
        let Some(r) = cx.e.find_inst_handle(h) else {
            return err("handle does not point to an object instance!");
        };
        match cx.e.instance(r) {
            Some(x) => inst = Some(x),
            None => return err("handle does not point to an object instance!"),
        }
        inst_ref = r;
        nidx = 1;
        objc -= 1;
    }
    if objc < 2 {
        return err(wrong_args(objv, 0, "object <handle> <option> ..."));
    }
    let thisobj = match &inst {
        Some(i) => i.thisobject,
        None => match cx.e.top_obj() {
            Some(o) => o,
            None => return err("No current object"),
        },
    };
    let idx = get_index(
        arg(objv, 1 + nidx),
        &[
            "make", "name", "parts", "library", "handle", "hide", "unhide", "bbox",
        ],
        "option",
        false,
    )
    .map_err(Some)?;
    let libno = cx.e.doc.lib_of(thisobj);
    if matches!(idx, 3 | 5 | 6) && libno.is_none() {
        return err("No such object.");
    }
    let mut result = None;
    match idx {
        7 => {
            let b = cx.e.doc.obj(thisobj).map(|o| o.bbox).unwrap_or_default();
            result = Some(format!(
                "{} {} {} {}",
                b.lowerleft.x,
                b.lowerleft.y,
                b.lowerleft.x as i32 + b.width as i32,
                b.lowerleft.y as i32 + b.height as i32
            ));
        }
        4 => {
            if objc == 3 {
                match cx.e.name_to_inst(arg(objv, nidx + 2), true) {
                    None => return err("Object is not loaded."),
                    Some(r) => inst_ref = r,
                }
            }
            result = Some(handle_str(cx.e.inst_handle(inst_ref)));
        }
        3 => {
            let lib = libno.unwrap_or(0);
            if objc == 3 {
                let lv: Vec<String> = objv
                    .get(objc - 2 + nidx..)
                    .map(|s| s.to_vec())
                    .unwrap_or_default();
                let (_, target, _) = parse_lib_args(cx, &lv).map_err(Some)?;
                if target >= 0 && target as usize != lib {
                    if let Some(l) = cx.e.doc.libs.get_mut(lib) {
                        l.objects.retain(|&o| o != thisobj);
                        l.instlist.retain(|(i, _)| i.thisobject != thisobj);
                    }
                    let li = rxc_format::reader::instance_defaults(&cx.e.doc, thisobj);
                    if let Some(l) = cx.e.doc.libs.get_mut(target as usize) {
                        l.objects.push(thisobj);
                        l.instlist.push((li, false));
                    }
                }
            }
            result = Some((lib + 1).to_string());
        }
        5 | 6 => {
            if let Some(o) = cx.e.doc.obj_mut(thisobj) {
                o.hidden = idx == 5;
            }
        }
        0 => {
            if cx.e.sel.is_empty() && nidx == 0 {
                let nv: Vec<String> = objv.get(2..objc).map(|s| s.to_vec()).unwrap_or_default();
                let r = parse_element_args(cx.e, &nv, None, ALL_TYPES);
                match r {
                    Err(m) => {
                        if !force {
                            return err(m);
                        }
                    }
                    Ok(_) => {
                        if !force && cx.e.sel.is_empty() {
                            return err("Cannot create empty object.  Use \"-force\" option.");
                        }
                    }
                }
            } else if nidx == 1 {
                return err("\"object <handle> make\" is illegal");
            } else if objc < 3 {
                return err(wrong_args(
                    objv,
                    1,
                    "make <name> [element_list] [<library>]",
                ));
            }
            let lib = if objc >= 4 {
                let lv: Vec<String> = objv
                    .get(objc - 2..objc)
                    .map(|s| s.to_vec())
                    .unwrap_or_default();
                parse_lib_args(cx, &lv)
                    .ok()
                    .map(|x| x.1)
                    .filter(|&l| l >= 0)
                    .map(|l| l as usize)
            } else {
                None
            };
            let name = arg(objv, nidx + 2).to_string();
            let h = with_ev!(cx, |e, ev| e.make_object(lib, &name, force, ev)).map_err(Some)?;
            result = Some(h.map(handle_str).unwrap_or_else(|| "H00000000".into()));
        }
        1 => {
            let mut r = String::new();
            if nidx == 1 || cx.e.sel.is_empty() {
                if objc == 3 {
                    let n = arg(objv, nidx + 2).to_string();
                    if let Some(o) = cx.e.doc.obj_mut(thisobj) {
                        o.name = n;
                    }
                    rxc_format::reader::checkname(&mut cx.e.doc, thisobj);
                }
                let n = cx.e.doc.name(thisobj).to_string();
                append_element(&mut r, &n);
            } else {
                for el in sel_elems(cx) {
                    if let Kind::Instance(i) = &el.kind {
                        let n = cx.e.doc.name(i.thisobject).to_string();
                        append_element(&mut r, &n);
                    }
                }
            }
            result = Some(r);
        }
        _ => {
            if nidx == 1 || cx.e.sel.is_empty() {
                let hs = cx.e.handles(thisobj);
                result = Some(format_list(
                    &hs.iter().map(|h| handle_str(*h)).collect::<Vec<_>>(),
                ));
            } else {
                let mut l = Vec::new();
                for el in sel_elems(cx) {
                    if let Kind::Instance(i) = &el.kind {
                        l.push(cx.e.doc.name(i.thisobject).to_string());
                        let hs = cx.e.handles(i.thisobject);
                        l.push(format_list(
                            &hs.iter().map(|h| handle_str(*h)).collect::<Vec<_>>(),
                        ));
                    }
                }
                result = Some(format_list(&l));
            }
        }
    }
    cx.done(objv, result)
}

/// `fontstyle` / `fontencoding` from `label style|encoding <value>`: in the text modes part
/// of the edit in progress, otherwise one undo step.
// Ported from xcircuit src/tclxcircuit.c (xctcl_label: StyleIdx, EncodingIdx)
fn set_font_change(cx: &mut Cx, ch: rxc_engine::text::FontChange) -> Result<(), Option<String>> {
    let text = cx.e.eventmode == TEXT_MODE || cx.e.eventmode == ETEXT_MODE;
    if text {
        with_ev!(cx, |e, ev| e.change_font(ch, ev));
        Ok(())
    } else {
        let r = with_ev!(cx, |e, ev| e
            .atomic("Font", Undo::Record, |e| Ok(e.change_font(ch, ev))));
        r.map(|_| ()).map_err(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append() {
        let mut s = String::new();
        append_element(&mut s, "a b");
        append_element(&mut s, "#x");
        assert_eq!(s, "{a b} #x");
        let mut m = "Unknown color name ".to_string();
        append_element(&mut m, "#336699");
        assert_eq!(m, "Unknown color name #336699");
    }
}
