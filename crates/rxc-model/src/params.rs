// SPDX-License-Identifier: MIT
//! Parameters: lookup, label strings with parameter values spliced in, numeric
//! substitution into elements, and expression evaluation through a host hook.
//!
//! Ported from xcircuit src/parameter.c (find_param, match_instance_param, epsubstitute,
//! opsubstitute), src/text.c (linkstring, nextstringpart, xcstringtostring/textprint,
//! charprint) and src/tclxcircuit.c (evaluate_raw, evaluate_expr).

use crate::*;

/// Result code of evaluating a Tcl script (`TCL_OK`, `TCL_ERROR`, `TCL_RETURN`, ...).
pub const TCL_OK: i32 = 0;
pub const TCL_ERROR: i32 = 1;
pub const TCL_RETURN: i32 = 2;

/// Host hook that evaluates expression parameters (Tcl scripts). The format and render
/// layers call it; the scripting layer implements it with `rxc-tcl`.
pub trait ExprEval {
    /// Evaluate `script`; return the Tcl result code and the result (or error message).
    fn eval(&mut self, script: &str) -> (i32, String);
}

/// An evaluator that has no interpreter: every expression is an error.
pub struct NoEval;

impl ExprEval for NoEval {
    fn eval(&mut self, _script: &str) -> (i32, String) {
        (TCL_ERROR, "no Tcl interpreter".to_string())
    }
}

/// `match_param` on a parameter list.
pub fn match_param<'a>(params: &'a [OParam], key: &str) -> Option<&'a OParam> {
    params.iter().find(|p| p.key == key)
}

/// `find_param`: the instance value, or the object default; an instance value hides an
/// expression default only if it is itself an expression.
pub fn find_param<'a>(
    inst: &'a Instance,
    objparams: &'a [OParam],
    key: &str,
) -> Option<&'a OParam> {
    let fparam = match_param(&inst.params, key);
    let ops = match_param(objparams, key);
    match (fparam, ops) {
        (None, o) => o,
        (Some(f), Some(o)) if o.value.type_code() == XC_EXPR && f.value.type_code() != XC_EXPR => {
            Some(o)
        }
        (Some(f), _) => Some(f),
    }
}

/// Context for resolving parameters of one object (instance values + defaults).
pub struct ParamCtx<'a> {
    /// The object's own parameters (defaults).
    pub objparams: &'a [OParam],
    /// The calling instance, if any.
    pub inst: Option<&'a Instance>,
}

impl<'a> ParamCtx<'a> {
    pub fn find(&self, key: &str) -> Option<&'a OParam> {
        match self.inst {
            Some(i) => find_param(i, self.objparams, key),
            None => match_param(self.objparams, key),
        }
    }
}

const MAX_PARAM_DEPTH: usize = 32;

/// Walk a label string as `nextstringpart` does, splicing parameter values in. Each
/// spliced value ends with its `ParamEnd`. A missing parameter (with an instance) is
/// skipped; with no instance, or a value without `ParamEnd`, the string stops there, as in
/// the C code. Expression values use the instance's last result when `compute_exprs` is
/// false and it exists; otherwise they are evaluated with `eval`.
pub fn resolve_string(
    parts: &[StringPart],
    ctx: &ParamCtx<'_>,
    compute_exprs: bool,
    eval: &mut dyn ExprEval,
) -> Vec<StringPart> {
    let mut out = Vec::new();
    resolve_into(parts, ctx, compute_exprs, eval, &mut out, 0);
    out
}

/// Whether [`resolve_string`] would change the string.
pub fn has_params(parts: &[StringPart]) -> bool {
    let param = |p| matches!(p, &StringPart::ParamStart(_) | &StringPart::ParamEnd);
    parts.iter().any(param)
}

fn resolve_into(
    parts: &[StringPart],
    ctx: &ParamCtx<'_>,
    compute_exprs: bool,
    eval: &mut dyn ExprEval,
    out: &mut Vec<StringPart>,
    depth: usize,
) -> bool {
    for part in parts {
        match part {
            StringPart::ParamStart(key) => {
                out.push(part.clone());
                if depth >= MAX_PARAM_DEPTH {
                    return false;
                }
                let Some(ops) = ctx.find(key) else {
                    if ctx.inst.is_none() {
                        return false; // linkstring returns NULL: the string ends
                    }
                    continue; // skip to the part after PARAM_START
                };
                let value: Vec<StringPart> = match &ops.value {
                    ParamValue::String(s) => s.clone(),
                    ParamValue::Int(i) => vec![
                        StringPart::Text(format!("{:12}", i).into_bytes()),
                        StringPart::ParamEnd,
                    ],
                    ParamValue::Float(f) => {
                        vec![
                            StringPart::Text(crate::cfmt::g(*f as f64).into_bytes()),
                            StringPart::ParamEnd,
                        ]
                    }
                    ParamValue::Expr(_) => {
                        let stored = if !compute_exprs {
                            ctx.inst
                                .and_then(|i| match_param(&i.params, key))
                                .and_then(|ip| match &ip.value {
                                    ParamValue::String(s) => Some(s.clone()),
                                    _ => None,
                                })
                        } else {
                            None
                        };
                        match stored {
                            Some(s) => s,
                            None => {
                                let r = evaluate_expr_readonly(ctx, ops, eval);
                                match r {
                                    Some(t) => vec![StringPart::Text(t), StringPart::ParamEnd],
                                    None => return false,
                                }
                            }
                        }
                    }
                };
                // The value must end with PARAM_END, else the string ends.
                let Some(end) = value.iter().position(|p| matches!(p, StringPart::ParamEnd)) else {
                    return false;
                };
                let inner = value.get(..end).unwrap_or(&[]);
                if !resolve_into(inner, ctx, compute_exprs, eval, out, depth + 1) {
                    return false;
                }
                out.push(StringPart::ParamEnd);
            }
            StringPart::ParamEnd => {
                // A PARAM_END in the top-level string ends it (nextpart = NULL).
                out.push(StringPart::ParamEnd);
                return false;
            }
            other => out.push(other.clone()),
        }
    }
    true
}

/// `charprint` for text bytes (printable as is, others as "/ooo").
fn push_printable(out: &mut Vec<u8>, bytes: &[u8]) {
    for &c in bytes {
        if crate::cfmt::is_print(c) {
            out.push(c);
        } else {
            out.extend_from_slice(format!("/{:03o}", c).as_bytes());
        }
    }
}

/// `textprint`: the text of a (resolved) string, without controls; an overline prints
/// as "!".
pub fn textprint_resolved(parts: &[StringPart]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        match p {
            StringPart::Text(t) => push_printable(&mut out, t),
            StringPart::Overline => out.push(b'!'),
            _ => {}
        }
    }
    out
}

/// `textprint` with parameter resolution (expressions not recomputed).
pub fn textprint(parts: &[StringPart], ctx: &ParamCtx<'_>, eval: &mut dyn ExprEval) -> Vec<u8> {
    textprint_resolved(&resolve_string(parts, ctx, false, eval))
}

/// `stringprint`-like display of a string with controls named (for messages).
pub fn stringprint_resolved(parts: &[StringPart]) -> String {
    let mut out = String::new();
    for p in parts {
        match p {
            StringPart::Text(t) => {
                let mut b = Vec::new();
                push_printable(&mut b, t);
                out.push_str(&String::from_utf8_lossy(&b));
            }
            StringPart::Font(_) => out.push_str("Font"),
            _ => {}
        }
    }
    out
}

thread_local! {
    static EVAL_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Nesting guard for [`evaluate_raw`] across all recursion paths (direct `@key`
/// references and string parameters that contain expressions).
struct EvalDepth;

impl EvalDepth {
    fn enter() -> Option<EvalDepth> {
        EVAL_DEPTH.with(|d| {
            let n = d.get();
            if n >= MAX_PARAM_DEPTH {
                None
            } else {
                d.set(n + 1);
                Some(EvalDepth)
            }
        })
    }
}

impl Drop for EvalDepth {
    fn drop(&mut self) {
        EVAL_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Substitute `@key` references and evaluate an expression parameter (`evaluate_raw`).
/// Returns (status, result text as bytes).
pub fn evaluate_raw(
    ctx: &ParamCtx<'_>,
    ops: &OParam,
    eval: &mut dyn ExprEval,
) -> Option<(i32, Vec<u8>)> {
    let ParamValue::Expr(src) = &ops.value else {
        return None;
    };
    // Expression parameters that refer to each other in a cycle (a = @b, b = @a) recurse
    // without end in the C program; stop at MAX_PARAM_DEPTH nested evaluations.
    let Some(_depth) = EvalDepth::enter() else {
        return Some((
            TCL_ERROR,
            b"parameter expressions nested too deeply".to_vec(),
        ));
    };
    let mut expr: Vec<u8> = src.as_bytes().to_vec();
    let mut pnext = 0usize;
    let mut guard = 0;
    while let Some(off) = expr
        .get(pnext..)
        .and_then(|s| s.iter().position(|&c| c == b'@'))
    {
        guard += 1;
        if guard > 1000 || expr.len() > 1 << 20 {
            break;
        }
        let pptr = pnext + off + 1;
        let mut pkey = pptr;
        while pkey < expr.len() && !crate::cfmt::is_space(expr[pkey]) {
            if matches!(expr[pkey], b'{' | b'}' | b'[' | b']' | b'(' | b')' | b',') {
                break;
            }
            pkey += 1;
        }
        if pkey <= pptr {
            pnext = pptr;
            continue;
        }
        let key = String::from_utf8_lossy(&expr[pptr..pkey]).to_string();
        let mut ips: Option<OParam> = ctx.find(&key).cloned();
        if ips
            .as_ref()
            .is_some_and(|p| p.key == ops.key && p.value == ops.value)
        {
            ips = None; // a reference to oneself is plain text
        }
        if ips.is_none() {
            if let Some(name) = key.strip_prefix("p_") {
                let inst = ctx.inst;
                let v = match name {
                    "rotation" => Some(ParamValue::Float(inst.map(|i| i.rotation).unwrap_or(0.0))),
                    "xposition" => Some(ParamValue::Int(
                        inst.map(|i| i.position.x as i32).unwrap_or(0),
                    )),
                    "yposition" => Some(ParamValue::Int(
                        inst.map(|i| i.position.y as i32).unwrap_or(0),
                    )),
                    "scale" => Some(ParamValue::Float(inst.map(|i| i.scale).unwrap_or(1.0))),
                    "color" => Some(ParamValue::Int(DEFAULTCOLOR)),
                    "top_xposition" | "top_yposition" => Some(ParamValue::Int(0)),
                    "top_rotation" => Some(ParamValue::Float(0.0)),
                    "top_scale" => Some(ParamValue::Float(1.0)),
                    _ => None,
                };
                ips = v.map(|value| OParam {
                    key: key.clone(),
                    which: 0,
                    value,
                });
            }
        }
        match ips {
            Some(p) => {
                let promoted: Vec<u8> = match &p.value {
                    ParamValue::Int(i) => format!("{}", i).into_bytes(),
                    ParamValue::Float(f) => crate::cfmt::g(*f as f64).into_bytes(),
                    ParamValue::String(s) => textprint(s, ctx, eval),
                    ParamValue::Expr(_) => match evaluate_expr_readonly(ctx, &p, eval) {
                        Some(t) => t,
                        None => break,
                    },
                };
                let mut newexpr = expr[..pptr - 1].to_vec();
                newexpr.extend_from_slice(&promoted);
                pnext = newexpr.len();
                newexpr.extend_from_slice(&expr[pkey..]);
                expr = newexpr;
            }
            None => pnext = pkey,
        }
    }
    let script = String::from_utf8_lossy(&expr).to_string();
    let (status, result) = eval.eval(&script);
    Some((status, result.into_bytes()))
}

/// Convert two-byte UTF-8 sequences in a Tcl result back to 8-bit characters
/// (`evaluate_expr`).
fn fold_utf8(r: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(r.len());
    let mut i = 0;
    while i < r.len() {
        let c = r[i];
        let n = r.get(i + 1).copied().unwrap_or(0);
        if c >= 0o300 && n >= 0o200 {
            out.push((((c & !0o300) as u32) << 6 | (n & 0o77) as u32) as u8);
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// `evaluate_expr` without storing the result in the instance.
pub fn evaluate_expr_readonly(
    ctx: &ParamCtx<'_>,
    ops: &OParam,
    eval: &mut dyn ExprEval,
) -> Option<Vec<u8>> {
    let ips = ctx.inst.and_then(|i| match_param(&i.params, &ops.key));
    let (status, raw) = evaluate_raw(ctx, ops, eval)?;
    let mut rexpr = raw;
    if status == TCL_ERROR {
        if let Some(ParamValue::String(s)) = ips.map(|p| &p.value) {
            rexpr = textprint(s, ctx, eval);
        }
    }
    if status == TCL_OK || status == TCL_RETURN {
        rexpr = fold_utf8(&rexpr);
    }
    Some(rexpr)
}

/// `evaluate_expr`: evaluate and, when it succeeds and there is an instance, store the
/// result in the instance's parameters (string for substring/expression parameters,
/// int for colors, float otherwise), as the C code does.
pub fn evaluate_expr(
    objparams: &[OParam],
    inst: Option<&mut Instance>,
    ops: &OParam,
    eval: &mut dyn ExprEval,
) -> Option<Vec<u8>> {
    let (status, rexpr, ips_is_expr) = {
        let ctx = ParamCtx {
            objparams,
            inst: inst.as_deref(),
        };
        let ips = ctx.inst.and_then(|i| match_param(&i.params, &ops.key));
        let ips_is_expr = ips.is_some_and(|p| p.value.type_code() == XC_EXPR);
        let (status, raw) = evaluate_raw(&ctx, ops, eval)?;
        let mut rexpr = raw;
        if status == TCL_ERROR {
            if let Some(ParamValue::String(s)) = ips.map(|p| &p.value) {
                rexpr = textprint(s, &ctx, eval);
            }
        }
        if status == TCL_OK || status == TCL_RETURN {
            rexpr = fold_utf8(&rexpr);
        }
        (status, rexpr, ips_is_expr)
    };
    if ips_is_expr {
        return Some(rexpr);
    }
    if status == TCL_OK {
        if let Some(pinst) = inst {
            let value = match ops.which {
                P_SUBSTRING | P_EXPRESSION => {
                    ParamValue::String(vec![StringPart::Text(rexpr.clone()), StringPart::ParamEnd])
                }
                P_COLOR => ParamValue::Int(crate::cfmt::scan_i_str(&rexpr).unwrap_or(0)),
                _ => ParamValue::Float(crate::cfmt::scan_f(&rexpr).unwrap_or(0.0)),
            };
            match pinst.params.iter_mut().find(|p| p.key == ops.key) {
                Some(p) => {
                    // An existing float/int keeps its type unless promoted, as in C
                    // (the C code only rewrites the value and sets the type).
                    p.value = value;
                }
                None => pinst.params.insert(
                    0,
                    OParam {
                        key: ops.key.clone(),
                        which: ops.which,
                        value,
                    },
                ),
            }
        }
    }
    Some(rexpr)
}

/// Numeric value of a parameter as `epsubstitute` promotes it: (ival, fval).
fn param_numbers(
    dps: &OParam,
    objparams: &[OParam],
    inst: &mut Option<&mut Instance>,
    eval: &mut dyn ExprEval,
    prev: (i32, f32),
) -> Option<(i32, f32)> {
    let round = |f: f32| -> i32 { rxc_geom::to_int(f as f64 + if f < 0.0 { -0.5 } else { 0.5 }) };
    match &dps.value {
        ParamValue::Int(i) => Some((*i, *i as f32)),
        ParamValue::Float(f) => Some((round(*f), *f)),
        ParamValue::String(s) => {
            let ctx = ParamCtx {
                objparams,
                inst: inst.as_deref(),
            };
            let t = textprint(s, &ctx, eval);
            match crate::cfmt::scan_f(&t) {
                Some(f) => Some((round(f), f)),
                None => Some((0, prev.1)),
            }
        }
        ParamValue::Expr(_) => {
            let r = evaluate_expr(objparams, inst.as_deref_mut(), dps, eval)?;
            match crate::cfmt::scan_f(&r) {
                Some(f) => Some((round(f), f)),
                None => Some(prev),
            }
        }
    }
}

fn set_x(p: &mut Point, v: i32) {
    p.x = v as i16;
}
fn set_y(p: &mut Point, v: i32) {
    p.y = v as i16;
}

/// Apply a position value to a path (all points shifted if `k < 0`).
fn path_position(path: &mut Path, elem: i16, k: i32, ival: i32, is_x: bool, recalc: &mut bool) {
    let get = |e: &Element| -> Option<i16> {
        match &e.kind {
            Kind::Polygon(p) => p.points.first().map(|q| if is_x { q.x } else { q.y }),
            Kind::Spline(s) => Some(if is_x { s.ctrl[0].x } else { s.ctrl[0].y }),
            _ => None,
        }
    };
    if k < 0 {
        let Some(first) = path.parts.first().and_then(get) else {
            return;
        };
        let diff = ival - first as i32;
        for e in path.parts.iter_mut() {
            match &mut e.kind {
                Kind::Polygon(p) => {
                    for q in p.points.iter_mut() {
                        if is_x {
                            q.x = (q.x as i32 + diff) as i16;
                        } else {
                            q.y = (q.y as i32 + diff) as i16;
                        }
                    }
                }
                Kind::Spline(s) => {
                    for q in s.ctrl.iter_mut() {
                        if is_x {
                            q.x = (q.x as i32 + diff) as i16;
                        } else {
                            q.y = (q.y as i32 + diff) as i16;
                        }
                    }
                    *recalc = true;
                }
                _ => {}
            }
        }
    } else if let Some(e) = path.parts.get_mut(elem.max(0) as usize) {
        match &mut e.kind {
            Kind::Polygon(p) => {
                if let Some(q) = p.points.get_mut(k as usize) {
                    if is_x {
                        set_x(q, ival)
                    } else {
                        set_y(q, ival)
                    }
                }
            }
            Kind::Spline(s) => {
                if let Some(q) = s.ctrl.get_mut(k as usize) {
                    if is_x {
                        set_x(q, ival)
                    } else {
                        set_y(q, ival)
                    }
                }
                *recalc = true;
            }
            _ => {}
        }
    }
}

/// `epsubstitute`: write parameter values into one element. Returns the C return value
/// (-1, 0 or 1) and whether arcs/splines need recalculation.
pub fn epsubstitute(
    elem: &mut Element,
    objparams: &[OParam],
    mut inst: Option<&mut Instance>,
    eval: &mut dyn ExprEval,
) -> (i32, bool) {
    let mut retval = -1;
    let mut recalc = false;
    let mut nums = (0i32, 0.0f32);
    let passed = elem.passed.clone();
    for epp in &passed {
        let ops = match_param(objparams, &epp.key).cloned();
        let dps = match inst.as_deref() {
            Some(i) => find_param(i, objparams, &epp.key).cloned(),
            None => ops.clone(),
        };
        let Some(dps) = dps else { continue };
        match param_numbers(&dps, objparams, &mut inst, eval, nums) {
            Some(n) => nums = n,
            None => continue, // expression could not be evaluated
        }
        let (ival, fval) = nums;
        let Some(ops) = ops else { continue };

        if epp.flags & P_INDIRECT != 0 {
            if let EParamData::RefKey(refkey) = &epp.pdata {
                // Indirect: copy the value into the instance's own parameter.
                if let Kind::Instance(child) = &mut elem.kind {
                    child.params.retain(|p| &p.key != refkey);
                    let mut newop = dps.clone();
                    newop.key = refkey.clone();
                    child.params.insert(0, newop);
                }
                continue;
            }
        }

        let (pelem, k) = if elem.type_code() == PATH {
            let (a, b) = epp.pathpt();
            (a, b as i32)
        } else {
            (0, epp.pointno())
        };
        match ops.which {
            P_POSITION_X | P_POSITION_Y => {
                let is_x = ops.which == P_POSITION_X;
                retval = retval.max(1);
                match &mut elem.kind {
                    Kind::Path(p) => path_position(p, pelem, k, ival, is_x, &mut recalc),
                    Kind::Polygon(p) => {
                        if k < 0 {
                            if let Some(first) = p.points.first().copied() {
                                let diff =
                                    ival - if is_x { first.x as i32 } else { first.y as i32 };
                                for q in p.points.iter_mut() {
                                    if is_x {
                                        q.x = (q.x as i32 + diff) as i16;
                                    } else {
                                        q.y = (q.y as i32 + diff) as i16;
                                    }
                                }
                            }
                        } else if let Some(q) = p.points.get_mut(k as usize) {
                            if is_x {
                                set_x(q, ival)
                            } else {
                                set_y(q, ival)
                            }
                        }
                    }
                    Kind::Spline(s) => {
                        if k < 0 {
                            let first = s.ctrl[0];
                            let diff = ival - if is_x { first.x as i32 } else { first.y as i32 };
                            for q in s.ctrl.iter_mut() {
                                if is_x {
                                    q.x = (q.x as i32 + diff) as i16;
                                } else {
                                    q.y = (q.y as i32 + diff) as i16;
                                }
                            }
                        } else if let Some(q) = s.ctrl.get_mut(k as usize) {
                            if is_x {
                                set_x(q, ival)
                            } else {
                                set_y(q, ival)
                            }
                        }
                        recalc = true;
                    }
                    Kind::Label(l) => {
                        if is_x {
                            set_x(&mut l.position, ival)
                        } else {
                            set_y(&mut l.position, ival)
                        }
                    }
                    Kind::Instance(i) => {
                        if is_x {
                            set_x(&mut i.position, ival)
                        } else {
                            set_y(&mut i.position, ival)
                        }
                    }
                    Kind::Arc(a) => {
                        if is_x {
                            set_x(&mut a.position, ival)
                        } else {
                            set_y(&mut a.position, ival)
                        }
                    }
                    Kind::Graphic(_) => {}
                }
            }
            P_STYLE => {
                retval = retval.max(0);
                match &mut elem.kind {
                    Kind::Polygon(p) => p.style = ival as u16,
                    Kind::Spline(s) => s.style = ival as u16,
                    Kind::Arc(a) => a.style = ival as u16,
                    Kind::Path(p) => p.style = ival as u16,
                    _ => {}
                }
            }
            P_ANCHOR => {
                retval = retval.max(1);
                if let Kind::Label(l) = &mut elem.kind {
                    l.anchor = ival as u16;
                }
            }
            P_ANGLE1 | P_ANGLE2 => {
                retval = retval.max(1);
                if let Kind::Arc(a) = &mut elem.kind {
                    // (The C code before the Rxcircuit fix wrote angle1 for both.)
                    if ops.which == P_ANGLE1 {
                        a.angle1 = fval;
                    } else {
                        a.angle2 = fval;
                    }
                    recalc = true;
                }
            }
            P_RADIUS => {
                retval = retval.max(1);
                if let Kind::Arc(a) = &mut elem.kind {
                    a.radius = ival as i16;
                    a.yaxis = ival as i16;
                    recalc = true;
                }
            }
            P_MINOR_AXIS => {
                retval = retval.max(1);
                if let Kind::Arc(a) = &mut elem.kind {
                    a.yaxis = ival as i16;
                    recalc = true;
                }
            }
            P_ROTATION => {
                retval = retval.max(1);
                match &mut elem.kind {
                    Kind::Label(l) => l.rotation = fval,
                    Kind::Instance(i) => i.rotation = fval,
                    _ => {}
                }
            }
            P_SCALE => {
                retval = retval.max(1);
                match &mut elem.kind {
                    Kind::Label(l) => l.scale = fval,
                    Kind::Instance(i) => i.scale = fval,
                    _ => {}
                }
            }
            P_LINEWIDTH => {
                retval = retval.max(0);
                match &mut elem.kind {
                    Kind::Polygon(p) => p.width = fval,
                    Kind::Spline(s) => s.width = fval,
                    Kind::Arc(a) => a.width = fval,
                    Kind::Path(p) => p.width = fval,
                    _ => {}
                }
            }
            P_COLOR => {
                retval = retval.max(0);
                elem.color = ival;
            }
            _ => {}
        }
    }
    (retval, recalc)
}

/// `opsubstitute`: substitute an instance's (or the defaults') parameter values into the
/// elements of object `obj`. Label expression parameters are recomputed first, which
/// stores their results in the instance.
pub fn opsubstitute(
    doc: &mut Doc,
    obj: ObjId,
    mut inst: Option<&mut Instance>,
    eval: &mut dyn ExprEval,
) -> i32 {
    let Some(o) = doc.obj(obj) else { return -1 };
    if o.params.is_empty() && inst.as_deref().is_none_or(|i| i.params.is_empty()) {
        return -1; // no value to substitute
    }

    // Recompute label expressions (nextstringpartrecompute) for their side effect of
    // storing results in the instance.
    for e in o.parts.iter() {
        if let Kind::Label(l) = &e.kind {
            for p in &l.string {
                if let StringPart::ParamStart(key) = p {
                    let ops = {
                        let ctx = ParamCtx {
                            objparams: &o.params,
                            inst: inst.as_deref(),
                        };
                        ctx.find(key).cloned()
                    };
                    if let Some(ops) = ops {
                        if ops.value.type_code() == XC_EXPR {
                            let _ = evaluate_expr(&o.params, inst.as_deref_mut(), &ops, eval);
                        }
                    }
                }
            }
        }
    }

    let mut retval = -1;
    if o.params.is_empty() {
        return -1;
    }
    // the object is changed (and copied, if it is shared) only for elements with parameters
    if o.parts.iter().any(|e| !e.passed.is_empty()) {
        let Some(o) = doc.obj_mut(obj) else { return -1 };
        let objparams = o.params.clone();
        for e in o.parts.iter_mut() {
            if e.passed.is_empty() {
                continue;
            }
            let (r, recalc) = epsubstitute(e, &objparams, inst.as_deref_mut(), eval);
            retval = r;
            if recalc {
                match &mut e.kind {
                    Kind::Arc(a) => a.calc(),
                    Kind::Spline(s) => s.calc(),
                    Kind::Path(p) => {
                        for q in p.parts.iter_mut() {
                            if let Kind::Spline(s) = &mut q.kind {
                                s.calc();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    retval
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Echoes the script, so substitution results are visible.
    struct Echo;
    impl ExprEval for Echo {
        fn eval(&mut self, script: &str) -> (i32, String) {
            (TCL_OK, script.to_string())
        }
    }

    #[test]
    fn expression_cycle_stops() {
        let params = vec![
            OParam {
                key: "a".into(),
                which: 0,
                value: ParamValue::Expr("@b".into()),
            },
            OParam {
                key: "b".into(),
                which: 0,
                value: ParamValue::Expr("@a".into()),
            },
        ];
        let ctx = ParamCtx {
            objparams: &params,
            inst: None,
        };
        // found by the fuzzer: a = @b, b = @a used to overflow the stack
        let r = evaluate_raw(&ctx, &params[0], &mut Echo);
        assert!(r.is_some());
        // the guard is released afterwards: a plain expression still evaluates
        let plain = OParam {
            key: "c".into(),
            which: 0,
            value: ParamValue::Expr("1 + 2".into()),
        };
        assert_eq!(
            evaluate_raw(&ctx, &plain, &mut Echo),
            Some((TCL_OK, b"1 + 2".to_vec()))
        );
    }
}
