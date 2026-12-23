// SPDX-License-Identifier: MIT
//! Writer for XCircuit PostScript drawings.
//!
//! Ported from xcircuit src/files.c (savefile, printobjects, printrefobjects,
//! printpageobject, printOneObject, printobjectparams, printparams, writelabel,
//! writesegment, writelabelsegs, nosprint, printRGBvalues, varpcheck, varcheck, varfcheck,
//! varpathcheck, dostcount, findfonts), src/libraries.c (pagetotals) and src/schema.c
//! (findsubschems, collectsubschems).

use crate::reader::{getpsscale, read_file, Env};
use rxc_model::cfmt::*;
use rxc_model::params::{evaluate_expr, opsubstitute, ExprEval, ParamCtx};
use rxc_model::*;

const OUTPUTWIDTH: i32 = 80;

/// Output buffer with XCircuit's column counter helpers.
pub struct Out {
    pub buf: Vec<u8>,
}

impl Out {
    fn new() -> Out {
        Out { buf: Vec::new() }
    }
    fn s(&mut self, t: &str) {
        self.buf.extend_from_slice(t.as_bytes());
    }
    fn b(&mut self, t: &[u8]) {
        self.buf.extend_from_slice(t);
    }
    /// `dostcount`
    fn stcount(&mut self, count: &mut i32, add: i32) {
        *count += add;
        if *count > OUTPUTWIDTH {
            *count = add;
            self.s("\n");
        }
    }
}

/// `printRGBvalues`: (text, ok)
pub fn rgb_values(doc: &Doc, index: i32, postfix: &str) -> (String, bool) {
    if index >= 0 {
        if let Some(c) = doc.colors.get(index as usize) {
            let f = |v: u16| fmt_wf((v as f32 / 65535.0) as f64, 4, 3);
            return (
                format!("{} {} {} {}", f(c.red), f(c.green), f(c.blue), postfix),
                true,
            );
        }
    }
    (format!("0 0 0 {postfix}"), index == DEFAULTCOLOR)
}

/// `nosprint`: a text segment as PostScript string(s); margin text is split at spaces.
fn nosprint(base: &[u8], margin: i32, extsegs: &mut i32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut text: Vec<u8> = base.to_vec();
    loop {
        let sptr: usize = if margin > 0 {
            match text.iter().rposition(|&c| c == b' ') {
                None => 0,
                Some(sp) => {
                    if sp + 1 >= text.len() {
                        let mut e = sp;
                        while e > 0 && text[e] == b' ' {
                            e -= 1;
                        }
                        match text[..=e.min(text.len().saturating_sub(1))]
                            .iter()
                            .rposition(|&c| c == b' ')
                        {
                            None => 0,
                            Some(p2) => p2 + 1,
                        }
                    } else {
                        sp + 1
                    }
                }
            }
        } else {
            0
        };
        let start = out.len();
        out.push(b'(');
        for &c in text.get(sptr..).unwrap_or(&[]) {
            if c > 126 {
                out.extend_from_slice(format!("\\{:3o}", c).as_bytes());
            } else {
                if c == b'(' || c == b')' || c == b'\\' {
                    out.push(b'\\');
                }
                out.push(c);
            }
        }
        if out.len() == start + 1 {
            out.pop();
        } else {
            out.extend_from_slice(b") ");
        }
        if sptr == 0 {
            break;
        }
        text.truncate(sptr);
        *extsegs += 1;
    }
    out
}

/// `writesegment`
fn writesegment(
    doc: &Doc,
    part: &StringPart,
    next: Option<&StringPart>,
    lastscale: &mut f32,
    lastfont: &mut i32,
    margin: &mut i32,
    extsegs: &mut i32,
    warn: &mut Vec<String>,
) -> Vec<u8> {
    let psname = |f: i32| {
        doc.fonts
            .get(f.max(0) as usize)
            .map(|x| x.psname.clone())
            .unwrap_or_default()
    };
    let t: String = match part {
        StringPart::ParamStart(k) => {
            let mut v = create_valid_psname(k.as_bytes(), true);
            v.push(b' ');
            return v;
        }
        StringPart::ParamEnd => String::new(),
        StringPart::Subscript => "{ss} ".into(),
        StringPart::Superscript => "{Ss} ".into(),
        StringPart::NormalScript => {
            *lastscale = 1.0;
            "{ns} ".into()
        }
        StringPart::Underline => "{ul} ".into(),
        StringPart::Overline => "{ol} ".into(),
        StringPart::NoLine => "{} ".into(),
        StringPart::HalfSpace => "{hS} ".into(),
        StringPart::QtrSpace => "{qS} ".into(),
        StringPart::Return(flags) => {
            *lastscale = 1.0;
            if *flags == 0 {
                "{CR} ".into()
            } else {
                String::new()
            }
        }
        StringPart::TabStop => "{Ts} ".into(),
        StringPart::TabForward => "{Tf} ".into(),
        StringPart::TabBackward => "{Tb} ".into(),
        StringPart::Font(f) => {
            *lastfont = *f;
            if !matches!(next, Some(StringPart::Scale(_))) {
                if *lastscale == 1.0 {
                    format!("{{/{} cf}} ", psname(*f))
                } else {
                    format!(
                        "{{/{} {} cf}} ",
                        psname(*f),
                        fmt_wf(*lastscale as f64, 5, 3)
                    )
                }
            } else {
                String::new()
            }
        }
        StringPart::Scale(s) => {
            if *lastfont == -1 {
                warn.push("Warning:  Font may not be the one that was intended.".into());
                *lastfont = 0;
            }
            *lastscale = *s;
            format!(
                "{{/{} {} cf}} ",
                psname(*lastfont),
                fmt_wf(*lastscale as f64, 5, 3)
            )
        }
        StringPart::Color(c) => {
            if *c == DEFAULTCOLOR {
                "{sce} ".into()
            } else {
                let (t, ok) = rgb_values(doc, *c, "scb} ");
                if ok {
                    format!("{{{t}")
                } else {
                    "{sce} ".into()
                }
            }
        }
        StringPart::MarginStop(w) => {
            *margin = *w;
            format!("{{{w} MR}} ")
        }
        StringPart::Kern(x, y) => format!("{{{x} {y} Kn}} "),
        StringPart::Text(t) => return nosprint(t, *margin, extsegs),
    };
    t.into_bytes()
}

/// `writelabel`: segments written in reverse order; returns the segment count.
fn writelabel(
    doc: &Doc,
    out: &mut Out,
    parts: &[StringPart],
    stcount: &mut i32,
    warn: &mut Vec<String>,
) -> i32 {
    let mut ostr: Vec<Vec<u8>> = Vec::new();
    let mut lastscale = 1.0f32;
    let mut lastfont = -1i32;
    let mut margin = 0;
    let mut extsegs = 0;
    let top_is_end = matches!(parts.first(), Some(StringPart::ParamEnd));
    for (i, p) in parts.iter().enumerate() {
        if top_is_end {
            ostr.push(b"() ".to_vec());
        } else {
            let t = writesegment(
                doc,
                p,
                parts.get(i + 1),
                &mut lastscale,
                &mut lastfont,
                &mut margin,
                &mut extsegs,
                warn,
            );
            if !t.is_empty() {
                ostr.push(t);
            }
        }
        if matches!(p, StringPart::ParamEnd) {
            break; // writesegment cuts the list at PARAM_END
        }
    }
    for o in ostr.iter().rev() {
        out.stcount(stcount, o.len() as i32);
        out.b(o);
    }
    ostr.len() as i32 + extsegs
}

/// `writelabelsegs`
fn writelabelsegs(
    doc: &Doc,
    out: &mut Out,
    stcount: &mut i32,
    parts: &[StringPart],
    warn: &mut Vec<String>,
) -> i32 {
    let Some(first) = parts.first() else { return 0 };
    let mut multi = parts.len() > 1 && !matches!(parts.get(1), Some(StringPart::ParamEnd));
    if !multi && !matches!(first, StringPart::Text(_) | StringPart::ParamEnd) {
        multi = true;
    }
    if multi {
        out.s("{");
        *stcount += 1;
    }
    let segs = writelabel(doc, out, parts, stcount, warn);
    if multi {
        out.s("} ");
        *stcount += 2;
    }
    segs
}

/// Saving state shared by the printing functions.
struct Saver<'a> {
    doc: &'a mut Doc,
    eval: &'a mut dyn ExprEval,
    out: Out,
    warn: Vec<String>,
    /// Current page while printing (`areawin->page`), for page parameters.
    page: usize,
}

impl<'a> Saver<'a> {
    /// `printobjectparams`
    fn printobjectparams(&mut self, obj: ObjId) {
        let params = self
            .doc
            .obj(obj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        if params.is_empty() {
            return;
        }
        self.out.s("<<");
        let mut st = 2i32;
        for ops in &params {
            let vk = create_valid_psname(ops.key.as_bytes(), true);
            self.out.s("/");
            self.out.b(&vk);
            self.out.s(" ");
            self.out.stcount(&mut st, vk.len() as i32 + 2);
            match &ops.value {
                ParamValue::Expr(src) => {
                    let r = evaluate_expr(&params, None, ops, self.eval).unwrap_or_default();
                    if ops.which == P_SUBSTRING || ops.which == P_EXPRESSION {
                        self.out.stcount(&mut st, 3 + r.len() as i32);
                        self.out.s("(");
                        self.out.b(&r);
                        self.out.s(") ");
                    } else if ops.which == P_COLOR {
                        match scan_int(&r, 0) {
                            Some(c) => {
                                self.out.s("{");
                                let (t, _) = rgb_values(self.doc, c.value, "} ");
                                self.out.stcount(&mut st, 1 + t.len() as i32);
                                self.out.s(&t);
                            }
                            None => {
                                self.out.stcount(&mut st, 8);
                                self.out.s("{0 0 0} ");
                            }
                        }
                    } else if scan_float(&r, 0).is_some() {
                        self.out.stcount(&mut st, 1 + r.len() as i32);
                        self.out.b(&r);
                        self.out.s(" ");
                    } else {
                        self.out.stcount(&mut st, 2);
                        self.out.s("0 ");
                    }
                    self.out.stcount(&mut st, 7 + src.len() as i32);
                    self.out.s("(");
                    self.out.s(src);
                    self.out.s(") pop ");
                }
                ParamValue::String(s) => {
                    let segs = writelabelsegs(self.doc, &mut self.out, &mut st, s, &mut self.warn);
                    if segs == 0 {
                        self.out.stcount(&mut st, 3);
                        self.out.s("() ");
                    }
                }
                ParamValue::Int(i) => {
                    let t = format!("{i} ");
                    self.out.stcount(&mut st, t.len() as i32);
                    self.out.s(&t);
                }
                ParamValue::Float(f) => {
                    let t = format!("{} ", fmt_g(*f as f64));
                    self.out.stcount(&mut st, t.len() as i32);
                    self.out.s(&t);
                }
            }
        }
        self.out.s(">> ");
        self.out.stcount(&mut st, 3);
    }

    /// `printparams` for an instance element.
    fn printparams(&mut self, inst: &mut Instance, passed: &[EParam], stcount: i32) -> i32 {
        if inst.params.is_empty() {
            return stcount;
        }
        let mut stcount = stcount;
        let objparams = self
            .doc
            .obj(inst.thisobject)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let mut loccount = 0i32;
        let mut instances = 0;
        let params = inst.params.clone();
        for ops in &params {
            let validref = create_valid_psname(ops.key.as_bytes(), true);
            let mut indirect = false;
            for epp in passed {
                if epp.flags & P_INDIRECT != 0 {
                    if let EParamData::RefKey(rk) = &epp.pdata {
                        if rk == &ops.key {
                            if instances == 0 {
                                self.out.s("<<");
                                loccount = stcount + 2;
                            }
                            instances += 1;
                            self.out
                                .stcount(&mut loccount, validref.len().saturating_sub(3) as i32);
                            self.out.s("/");
                            self.out.b(&validref);
                            self.out.s(" ");
                            self.out
                                .stcount(&mut loccount, epp.key.len().saturating_sub(1) as i32);
                            let vk = create_valid_psname(epp.key.as_bytes(), true);
                            self.out.b(&vk);
                            self.out.s(" ");
                            indirect = true;
                            break;
                        }
                    }
                }
            }
            if indirect {
                continue;
            }
            if instances == 0 {
                self.out.s("<<");
                loccount = stcount + 2;
            }
            instances += 1;
            self.out.stcount(&mut loccount, validref.len() as i32 + 2);
            self.out.s("/");
            self.out.b(&validref);
            self.out.s(" ");
            match &ops.value {
                ParamValue::String(s) => {
                    let segs =
                        writelabelsegs(self.doc, &mut self.out, &mut loccount, s, &mut self.warn);
                    if segs == 0 {
                        self.out.stcount(&mut stcount, 3);
                        self.out.s("() ");
                    }
                }
                ParamValue::Expr(src) => {
                    let r =
                        evaluate_expr(&objparams, Some(inst), ops, self.eval).unwrap_or_default();
                    self.out.stcount(&mut loccount, 3 + r.len() as i32);
                    self.out.s("(");
                    self.out.b(&r);
                    self.out.s(") ");
                    if let Some(ParamValue::Expr(osrc)) = objparams
                        .iter()
                        .find(|p| p.key == ops.key)
                        .map(|p| &p.value)
                    {
                        if osrc != src {
                            self.out.stcount(&mut loccount, 3 + src.len() as i32);
                            self.out.s("(");
                            self.out.s(src);
                            self.out.s(") pop ");
                        }
                    }
                }
                ParamValue::Int(i) => {
                    let t = if ops.which == P_COLOR {
                        let (t, _) = rgb_values(self.doc, *i, "} ");
                        format!("{{{t}")
                    } else {
                        format!("{i} ")
                    };
                    self.out.stcount(&mut loccount, t.len() as i32);
                    self.out.s(&t);
                }
                ParamValue::Float(f) => {
                    let t = format!("{} ", fmt_g(*f as f64));
                    self.out.stcount(&mut loccount, t.len() as i32);
                    self.out.s(&t);
                }
            }
        }
        if instances > 0 {
            self.out.s(">> ");
            loccount += 3;
        }
        loccount
    }

    /// `varpcheck`: write a point coordinate or its parameter key.
    fn varpcheck(
        &mut self,
        value: i16,
        params: &[OParam],
        pointno: i32,
        st: &mut i32,
        passed: &[EParam],
        which: u8,
    ) -> bool {
        let mut found: Option<(&EParam, &OParam)> = None;
        for epp in passed {
            let pn = epp.pointno();
            if pn != -1 && pn != pointno {
                continue;
            }
            if let Some(ops) = params.iter().find(|p| p.key == epp.key) {
                if ops.which == which {
                    found = Some((epp, ops));
                    break;
                }
            }
        }
        let text = match found {
            None => {
                if pointno == -1 {
                    return false;
                }
                format!("{} ", value as i32)
            }
            Some((epp, ops)) => {
                if epp.pointno() == -1 && pointno >= 0 {
                    let iv = match ops.value {
                        ParamValue::Int(i) => i,
                        ParamValue::Float(f) => f.to_bits() as i32,
                        _ => 0,
                    };
                    format!("{} ", value as i32 - iv)
                } else {
                    let k = epp.key.clone();
                    self.out.stcount(st, k.len() as i32 + 1);
                    self.out.s(&k);
                    self.out.s(" ");
                    return true;
                }
            }
        };
        self.out.stcount(st, text.len() as i32);
        self.out.s(&text);
        found.is_some()
    }

    fn varcheck(
        &mut self,
        value: i16,
        params: &[OParam],
        st: &mut i32,
        passed: &[EParam],
        which: u8,
    ) {
        self.varpcheck(value, params, 0, st, passed, which);
    }

    /// `varfcheck`
    fn varfcheck(
        &mut self,
        value: f32,
        params: &[OParam],
        st: &mut i32,
        passed: &[EParam],
        which: u8,
    ) {
        for epp in passed {
            if let Some(ops) = params.iter().find(|p| p.key == epp.key) {
                if ops.which == which {
                    let k = epp.key.clone();
                    self.out.stcount(st, k.len() as i32 + 1);
                    self.out.s(&k);
                    self.out.s(" ");
                    return;
                }
            }
        }
        let t = format!("{} ", fmt_wf(value as f64, 3, 3));
        self.out.stcount(st, t.len() as i32);
        self.out.s(&t);
    }

    /// `varpathcheck`
    fn varpathcheck(
        &mut self,
        value: i16,
        params: &[OParam],
        pointno: i32,
        st: &mut i32,
        elemidx: i16,
        passed: &[EParam],
        which: u8,
    ) -> bool {
        let mut found: Option<(&EParam, &OParam)> = None;
        for epp in passed {
            let (p0, p1) = epp.pathpt();
            if p0 != -1 && p1 as i32 != pointno {
                continue;
            }
            if p0 != -1 && p0 != elemidx {
                continue;
            }
            if let Some(ops) = params.iter().find(|p| p.key == epp.key) {
                if ops.which == which {
                    found = Some((epp, ops));
                    break;
                }
            }
        }
        let text = match found {
            None => {
                if pointno == -1 {
                    return false;
                }
                format!("{} ", value as i32)
            }
            Some((epp, ops)) => {
                if epp.pathpt().0 == -1 && pointno >= 0 {
                    let iv = match ops.value {
                        ParamValue::Int(i) => i,
                        _ => 0,
                    };
                    format!("{} ", value as i32 - iv)
                } else {
                    let k = epp.key.clone();
                    self.out.stcount(st, k.len() as i32 + 1);
                    self.out.s(&k);
                    self.out.s(" ");
                    return true;
                }
            }
        };
        self.out.stcount(st, text.len() as i32);
        self.out.s(&text);
        found.is_some()
    }

    fn xy(&mut self, p: Point, params: &[OParam], n: i32, st: &mut i32, passed: &[EParam]) {
        self.varpcheck(p.x, params, n, st, passed, P_POSITION_X);
        self.varpcheck(p.y, params, n, st, passed, P_POSITION_Y);
    }

    fn xypath(
        &mut self,
        p: Point,
        params: &[OParam],
        n: i32,
        st: &mut i32,
        elemidx: i16,
        passed: &[EParam],
    ) {
        self.varpathcheck(p.x, params, n, st, elemidx, passed, P_POSITION_X);
        self.varpathcheck(p.y, params, n, st, elemidx, passed, P_POSITION_Y);
    }

    fn addto(&mut self, params: &[OParam], st: &mut i32, passed: &[EParam], sx: &str, sy: &str) {
        if self.varpcheck(0, params, -1, st, passed, P_POSITION_X) {
            self.out.stcount(st, sx.len() as i32);
            self.out.s(sx);
        }
        if self.varpcheck(0, params, -1, st, passed, P_POSITION_Y) {
            self.out.stcount(st, sy.len() as i32);
            self.out.s(sy);
        }
    }

    /// `printOneObject`
    fn print_one_object(&mut self, obj: ObjId, ccolor: i32) {
        let mut curcolor = ccolor;
        let params = self
            .doc
            .obj(obj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        for idx in 0..n {
            let Some(mut e) = self.doc.obj(obj).and_then(|o| o.parts.get(idx)).cloned() else {
                break;
            };
            if let Kind::Polygon(p) = &e.kind {
                if p.style & FIXEDBBOX != 0 {
                    continue;
                }
            }
            let mut color_param = false;
            for epp in &e.passed {
                if let Some(ops) = params.iter().find(|p| p.key == epp.key) {
                    if ops.which == P_COLOR {
                        curcolor = ERRORCOLOR;
                        self.out.s(&epp.key);
                        self.out.s(" scb\n");
                        color_param = true;
                        break;
                    }
                }
            }
            if e.style().is_some_and(|s| s & CLIPMASK != 0) && !matches!(e.kind, Kind::Instance(_))
            {
                e.color = DEFAULTCOLOR;
            }
            if !color_param && e.color != curcolor {
                curcolor = e.color;
                if curcolor == DEFAULTCOLOR {
                    self.out.s("sce\n");
                } else {
                    let (t, ok) = rgb_values(self.doc, e.color, "scb\n");
                    if !ok {
                        self.out.s("sce\n");
                        curcolor = DEFAULTCOLOR;
                    } else {
                        self.out.s(&t);
                    }
                }
            }
            let mut st = 0i32;
            let passed = e.passed.clone();
            match &mut e.kind {
                Kind::Polygon(p) => {
                    self.varcheck(p.style as i16, &params, &mut st, &passed, P_STYLE);
                    self.varfcheck(p.width, &params, &mut st, &passed, P_LINEWIDTH);
                    for (i, q) in p.points.iter().enumerate() {
                        self.xy(*q, &params, i as i32, &mut st, &passed);
                    }
                    let t = format!("{} ", p.points.len() as i16);
                    self.out.stcount(&mut st, t.len() as i32);
                    self.out.s(&t);
                    self.addto(&params, &mut st, &passed, "addtox ", "addtoy ");
                    self.out.stcount(&mut st, 8);
                    self.out.s("polygon\n");
                }
                Kind::Path(path) => {
                    if let Some(first) = path.parts.first() {
                        match &first.kind {
                            Kind::Polygon(p) => {
                                if let Some(q) = p.points.first() {
                                    self.xypath(*q, &params, 0, &mut st, 0, &passed);
                                }
                            }
                            Kind::Spline(s) => {
                                self.xypath(s.ctrl[0], &params, 0, &mut st, 0, &passed)
                            }
                            _ => {}
                        }
                    }
                    self.out.stcount(&mut st, 9);
                    if self.varpathcheck(0, &params, -1, &mut st, 0, &passed, P_POSITION_X) {
                        self.out.stcount(&mut st, 8);
                        self.out.s("addtox1 ");
                    }
                    if self.varpathcheck(0, &params, -1, &mut st, 0, &passed, P_POSITION_Y) {
                        self.out.stcount(&mut st, 8);
                        self.out.s("addtoy1 ");
                    }
                    self.out.s("beginpath\n");
                    for (pi, q) in path.parts.iter().enumerate() {
                        let pi = pi as i16;
                        match &q.kind {
                            Kind::Polygon(p) => {
                                let mut k = p.points.len();
                                while k > 1 {
                                    k -= 1;
                                    if let Some(pt) = p.points.get(k) {
                                        self.xypath(*pt, &params, k as i32, &mut st, pi, &passed);
                                    }
                                }
                                let t = format!("{} ", (p.points.len() as i16).wrapping_sub(1));
                                self.out.stcount(&mut st, t.len() as i32);
                                self.out.s(&t);
                                if self.varpathcheck(
                                    0,
                                    &params,
                                    -1,
                                    &mut st,
                                    pi,
                                    &passed,
                                    P_POSITION_X,
                                ) {
                                    self.out.stcount(&mut st, 7);
                                    self.out.s("addtox ");
                                }
                                if self.varpathcheck(
                                    0,
                                    &params,
                                    -1,
                                    &mut st,
                                    pi,
                                    &passed,
                                    P_POSITION_Y,
                                ) {
                                    self.out.stcount(&mut st, 7);
                                    self.out.s("addtoy ");
                                }
                                self.out.stcount(&mut st, 6);
                                self.out.s("polyc\n");
                            }
                            Kind::Spline(s) => {
                                for (ci, c) in s.ctrl.iter().enumerate().skip(1) {
                                    self.xypath(*c, &params, ci as i32, &mut st, pi, &passed);
                                }
                                if self.varpathcheck(
                                    0,
                                    &params,
                                    -1,
                                    &mut st,
                                    pi,
                                    &passed,
                                    P_POSITION_X,
                                ) {
                                    self.out.stcount(&mut st, 8);
                                    self.out.s("addtox3 ");
                                }
                                if self.varpathcheck(
                                    0,
                                    &params,
                                    -1,
                                    &mut st,
                                    pi,
                                    &passed,
                                    P_POSITION_Y,
                                ) {
                                    self.out.stcount(&mut st, 8);
                                    self.out.s("addtoy3 ");
                                }
                                self.out.s("curveto\n");
                            }
                            _ => {}
                        }
                    }
                    self.varcheck(path.style as i16, &params, &mut st, &passed, P_STYLE);
                    self.varfcheck(path.width, &params, &mut st, &passed, P_LINEWIDTH);
                    self.out.s("endpath\n");
                }
                Kind::Spline(s) => {
                    self.varcheck(s.style as i16, &params, &mut st, &passed, P_STYLE);
                    self.varfcheck(s.width, &params, &mut st, &passed, P_LINEWIDTH);
                    for ci in [1usize, 2, 3, 0] {
                        self.xy(s.ctrl[ci], &params, ci as i32, &mut st, &passed);
                    }
                    self.addto(&params, &mut st, &passed, "addtox4 ", "addtoy4 ");
                    self.out.s("spline\n");
                }
                Kind::Arc(a) => {
                    self.varcheck(a.style as i16, &params, &mut st, &passed, P_STYLE);
                    self.varfcheck(a.width, &params, &mut st, &passed, P_LINEWIDTH);
                    self.xy(a.position, &params, 0, &mut st, &passed);
                    let r = a.radius.unsigned_abs() as i16;
                    self.varcheck(r, &params, &mut st, &passed, P_RADIUS);
                    if r == a.yaxis {
                        self.varfcheck(a.angle1, &params, &mut st, &passed, P_ANGLE1);
                        self.varfcheck(a.angle2, &params, &mut st, &passed, P_ANGLE2);
                        self.out.s("xcarc\n");
                    } else {
                        self.varcheck(
                            a.yaxis.unsigned_abs() as i16,
                            &params,
                            &mut st,
                            &passed,
                            P_MINOR_AXIS,
                        );
                        self.varfcheck(a.angle1, &params, &mut st, &passed, P_ANGLE1);
                        self.varfcheck(a.angle2, &params, &mut st, &passed, P_ANGLE2);
                        self.out.s("ellipse\n");
                    }
                }
                Kind::Instance(inst) => {
                    self.varfcheck(inst.scale, &params, &mut st, &passed, P_SCALE);
                    if inst.style & LINE_INVARIANT == 0 {
                        self.out.s("/sv ");
                    }
                    self.varfcheck(inst.rotation, &params, &mut st, &passed, P_ROTATION);
                    self.xy(inst.position, &params, 0, &mut st, &passed);
                    if inst.style & INST_NONETLIST != 0 {
                        self.out.s("/nn ");
                    }
                    opsubstitute(self.doc, inst.thisobject, Some(inst), self.eval);
                    self.printparams(inst, &passed, st);
                    let vn = create_valid_psname(self.doc.name(inst.thisobject).as_bytes(), false);
                    if !contains(&vn, b"::") {
                        self.out.s("::");
                    }
                    self.out.b(&vn);
                    self.out.s("\n");
                }
                Kind::Graphic(g) => {
                    let fname = self
                        .doc
                        .images
                        .get(g.image)
                        .map(|im| im.filename.clone())
                        .unwrap_or_default();
                    let base = rxc_model::path::basename(&fname).to_string();
                    self.out.s(&format!("/{base} "));
                    st += 2 + base.len() as i32;
                    self.varfcheck(g.scale, &params, &mut st, &passed, P_SCALE);
                    self.varfcheck(g.rotation, &params, &mut st, &passed, P_ROTATION);
                    self.xy(g.position, &params, 0, &mut st, &passed);
                    self.out.s("graphic\n");
                }
                Kind::Label(l) => {
                    if !matches!(l.string.first(), Some(StringPart::Font(_))) {
                        // temporary labels from the schematic capture system
                    } else {
                        let has_parameter = l
                            .string
                            .iter()
                            .any(|p| matches!(p, StringPart::ParamStart(_)));
                        if has_parameter {
                            self.out.s("mark ");
                            st += 5;
                        }
                        let segs =
                            writelabel(self.doc, &mut self.out, &l.string, &mut st, &mut self.warn);
                        if segs > 0 {
                            let t = if has_parameter {
                                "ctmk ".to_string()
                            } else {
                                format!("{} ", segs as i16)
                            };
                            self.out.stcount(&mut st, t.len() as i32);
                            self.out.s(&t);
                            self.varcheck(l.anchor as i16, &params, &mut st, &passed, P_ANCHOR);
                            self.varfcheck(l.rotation, &params, &mut st, &passed, P_ROTATION);
                            self.varfcheck(l.scale, &params, &mut st, &passed, P_SCALE);
                            self.xy(l.position, &params, 0, &mut st, &passed);
                            let kw = match l.pin {
                                LOCAL => "pinlabel\n",
                                GLOBAL => "pinglobal\n",
                                INFO => "infolabel\n",
                                _ => "label\n",
                            };
                            self.out.stcount(&mut st, kw.len() as i32);
                            self.out.s(kw);
                        }
                    }
                }
            }
            // write back mutations (instance parameters, clipmask color)
            if let Some(o) = self.doc.obj_mut(obj) {
                if let Some(slot) = o.parts.get_mut(idx) {
                    *slot = e;
                }
            }
        }
    }

    /// `printobjects`
    fn printobjects(&mut self, obj: ObjId, wrote: &mut Vec<ObjId>, ccolor: i32, depth: usize) {
        if wrote.contains(&obj) || depth > HIERARCHY_LIMIT {
            return;
        }
        let Some(o) = self.doc.obj(obj) else { return };
        if let (Some(ss), PRIMARY) = (o.symschem, o.schemtype) {
            self.printobjects(ss, wrote, ccolor, depth + 1);
        }
        let children: Vec<ObjId> = self
            .doc
            .obj(obj)
            .map(|o| {
                o.parts
                    .iter()
                    .filter_map(|e| e.as_instance().map(|i| i.thisobject))
                    .collect()
            })
            .unwrap_or_default();
        for c in children {
            self.printobjects(c, wrote, ccolor, depth + 1);
        }
        wrote.push(obj);
        let Some(o) = self.doc.obj(obj) else { return };
        let vn = create_valid_psname(o.name.as_bytes(), false);
        let mut head = Vec::new();
        head.extend_from_slice(b"/");
        if !contains(&vn, b"::") {
            head.extend_from_slice(b"::");
        }
        head.extend_from_slice(&vn);
        head.extend_from_slice(b" {\n");
        self.out.b(&head);
        for e in &o.parts {
            if let Kind::Polygon(p) = &e.kind {
                if p.style & FIXEDBBOX != 0 {
                    let (Some(p0), Some(p2)) = (p.points.first(), p.points.get(2)) else {
                        break;
                    };
                    let w = p2.x as i32 - p0.x as i32;
                    let h = p2.y as i32 - p0.y as i32;
                    self.out
                        .s(&format!("% {} {} {} {} bbox\n", p0.x, p0.y, w, h));
                    break;
                }
            }
        }
        let o = self.doc.obj(obj).cloned();
        let Some(o) = o else { return };
        if o.hidden {
            self.out.s("% hidden\n");
        }
        if let Some(ss) = o.symschem {
            let n = self.doc.name(ss).to_string();
            self.out.s(&format!("% {n} is_schematic\n"));
        } else if o.schemtype == TRIVIAL {
            self.out.s("% trivial\n");
        } else if o.schemtype == NONETWORK {
            self.out.s("% nonetwork\n");
        }
        self.printobjectparams(obj);
        self.out.s("begingate\n");
        opsubstitute(self.doc, obj, None, self.eval);
        self.print_one_object(obj, ccolor);
        self.out.s("endgate\n} def\n\n");
    }

    /// `printrefobjects`
    fn printrefobjects(&mut self, page_obj: ObjId, wrote: &mut Vec<ObjId>) {
        let Some(o) = self.doc.obj(page_obj) else {
            return;
        };
        if let (Some(ss), PRIMARY) = (o.symschem, o.schemtype) {
            self.printobjects(ss, wrote, DEFAULTCOLOR, 0);
        }
        let children: Vec<ObjId> = self
            .doc
            .obj(page_obj)
            .map(|o| {
                o.parts
                    .iter()
                    .filter_map(|e| e.as_instance().map(|i| i.thisobject))
                    .collect()
            })
            .unwrap_or_default();
        for c in children {
            self.printobjects(c, wrote, DEFAULTCOLOR, 0);
        }
    }

    /// `printpageobject`
    fn printpageobject(&mut self, obj: ObjId, page: usize, mpage: usize) {
        let Some(pg) = self.doc.pages.get(mpage).cloned() else {
            return;
        };
        let Some(pinst) = pg.pageinst.clone() else {
            return;
        };
        let rootptr: Option<String> = pg
            .filename
            .as_ref()
            .map(|f| rxc_model::path::basename(f).to_string());
        let psnorm = pg.outscale;
        let psscale = getpsscale(self.doc, psnorm, mpage);
        let (width, ox) = rxc_text::bbox::toplevelwidth(&pinst);
        let (height, oy) = rxc_text::bbox::toplevelheight(&pinst);
        let mut origin = Point::new(ox, oy);
        let mut corner = Point::new((ox as i32 + width) as i16, (oy as i32 + height) as i16);
        let (mut xmargin, mut ymargin): (f32, f32) = if pg.pmode & 1 != 0 {
            if pg.orient == 90 {
                (
                    (pg.pagesize.x as f32 - height as f32 * psscale) / 2.0,
                    (pg.pagesize.y as f32 - width as f32 * psscale) / 2.0,
                )
            } else {
                (
                    (pg.pagesize.x as f32 - width as f32 * psscale) / 2.0,
                    (pg.pagesize.y as f32 - height as f32 * psscale) / 2.0,
                )
            }
        } else {
            (pg.margins.x as f32, pg.margins.y as f32)
        };
        let o = self.doc.obj(obj).cloned();
        let Some(o) = o else { return };
        let framebox = o
            .parts
            .iter()
            .find_map(|e| e.as_polygon().filter(|p| p.style & BBOX != 0))
            .cloned();
        if let Some(fb) = &framebox {
            if !fb.points.is_empty() {
                let n = fb.points.len() as i32;
                let fcx: i32 = fb.points.iter().map(|p| p.x as i32).sum::<i32>() / n;
                let fcy: i32 = fb.points.iter().map(|p| p.y as i32).sum::<i32>() / n;
                xmargin += psscale * (origin.x as i32 + (width >> 1) - fcx) as f32;
                ymargin += psscale * (origin.y as i32 + (height >> 1) - fcy) as f32;
            }
        }
        let name = o.name.clone();
        if rootptr.as_deref().is_none_or(|r| r == name)
            || name.contains(' ')
            || name.contains("Page_")
        {
            self.out.s(&format!("%%Page: {page} {page}\n"));
        } else {
            self.out.s(&format!("%%Page: {name} {page}\n"));
        }
        if pg.orient == 90 {
            self.out.s("%%PageOrientation: Landscape\n");
        } else {
            self.out.s("%%PageOrientation: Portrait\n");
        }
        if pg.pmode & 1 != 0 {
            self.out.s(&format!(
                "%%PageBoundingBox: 0 0 {} {}\n",
                pg.pagesize.x, pg.pagesize.y
            ));
        } else if framebox.is_some() {
            self.out.s(&format!(
                "%%PageBoundingBox: {} {} {} {}\n",
                fmt_g(xmargin as f64),
                fmt_g(ymargin as f64),
                fmt_g((xmargin + psscale * width as f32) as f64),
                fmt_g((ymargin + psscale * height as f32) as f64)
            ));
        }
        self.out.s("/pgsave save def bop\n");
        if !o.params.is_empty() {
            self.printobjectparams(obj);
            self.out.s("begin\n");
        }
        if let Some(ss) = o.symschem {
            let sname = self.doc.name(ss).to_string();
            if self.doc.is_page(ss).is_none() {
                if !sname.contains("::") {
                    self.out.s(&format!("% ::{sname} is_symbol\n"));
                } else {
                    self.out.s(&format!("% {sname} is_symbol\n"));
                }
            } else if o.schemtype == SECONDARY {
                self.out.s(&format!("% {sname} is_primary\n"));
            } else {
                self.warn.push(format!("Something is wrong. . . schematic \"{name}\" is connected to schematic \"{sname}\" but is not declared secondary."));
            }
        }
        rxc_text::bbox::extendschembbox(&pinst, &mut origin, &mut corner);
        if pg.drawingscale.x != 1 || pg.drawingscale.y != 1 {
            self.out.s(&format!(
                "% {}:{} drawingscale\n",
                pg.drawingscale.x, pg.drawingscale.y
            ));
        }
        if pg.gridspace != 32.0 || pg.snapspace != 16.0 {
            self.out.s(&format!(
                "% {} {} gridspace\n",
                fmt_wf(pg.gridspace as f64, 4, 2),
                fmt_wf(pg.snapspace as f64, 4, 2)
            ));
        }
        if pg.orient == 90 {
            let a = rxc_geom::to_int((ymargin - xmargin) as f64);
            let b = rxc_geom::to_int(((corner.y as i32 - origin.y as i32) as f32 * psscale) as f64)
                .wrapping_add(rxc_geom::to_int((xmargin + ymargin) as f64))
                .wrapping_neg();
            self.out.s(&format!("90 rotate {a} {b} translate\n"));
        }
        self.out.s(&format!("{} ", fmt_wf(psnorm as f64, 5, 4)));
        if pg.coordstyle == CM {
            self.out.s("cmscale\n");
        } else {
            self.out.s("inchscale\n");
        }
        let lw = 1.3f64 * pg.wirewidth as f64;
        let tx = rxc_geom::to_int((xmargin / psscale) as f64).wrapping_sub(origin.x as i32);
        let ty = rxc_geom::to_int((ymargin / psscale) as f64).wrapping_sub(origin.y as i32);
        self.out.s(&format!(
            "{} setlinewidth {tx} {ty} translate\n\n",
            fmt_wf(lw, 5, 4)
        ));
        self.page = mpage;
        self.print_one_object(obj, DEFAULTCOLOR);
        if !o.params.is_empty() {
            self.out.s("end ");
        }
        self.out.s("pgsave restore showpage\n");
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// `findfonts`: fonts used by labels of an object and everything it instantiates.
fn findfonts(
    doc: &Doc,
    obj: ObjId,
    used: &mut [u16],
    depth: usize,
    seen: &mut std::collections::HashSet<ObjId>,
) {
    // (memoized: revisiting an object cannot add fonts; the C code recurses without
    // memory, which is exponential for deeply shared hierarchies)
    if depth > HIERARCHY_LIMIT || !seen.insert(obj) {
        return;
    }
    let Some(o) = doc.obj(obj) else { return };
    for e in &o.parts {
        match &e.kind {
            Kind::Label(l) => {
                for p in &l.string {
                    if let StringPart::Font(f) = p {
                        if let (Some(slot), Some(font)) =
                            (used.get_mut(*f as usize), doc.fonts.get(*f as usize))
                        {
                            if *slot == 0 {
                                *slot = 0x8000 | font.flags;
                            }
                        }
                    }
                }
            }
            Kind::Instance(i) => findfonts(doc, i.thisobject, used, depth + 1, seen),
            _ => {}
        }
    }
}

/// `findsubschems`
fn findsubschems(
    doc: &Doc,
    cschem: ObjId,
    level: usize,
    pagelist: &mut [i16],
    eval: &mut dyn ExprEval,
) -> i32 {
    findsubschems_m(
        doc,
        cschem,
        level,
        pagelist,
        eval,
        &mut std::collections::HashSet::new(),
    )
}

/// `findsubschems` with a memory of explored sub-hierarchies: a revisited object can
/// only add counts to pages already counted (callers test `> 0`), and skipping it keeps
/// deeply shared hierarchies linear instead of exponential.
fn findsubschems_m(
    doc: &Doc,
    cschem: ObjId,
    level: usize,
    pagelist: &mut [i16],
    eval: &mut dyn ExprEval,
    seen: &mut std::collections::HashSet<ObjId>,
) -> i32 {
    if level >= HIERARCHY_LIMIT {
        return -1;
    }
    let Some(o) = doc.obj(cschem) else { return 0 };
    for e in &o.parts {
        let Kind::Instance(ci) = &e.kind else {
            continue;
        };
        let Some(cobj) = doc.obj(ci.thisobject) else {
            continue;
        };
        if let Some(ss) = cobj.symschem {
            if let Some(pageno) = doc.is_page(ss) {
                let mut skip = false;
                let ctx_params = cobj.params.clone();
                let ctx = ParamCtx {
                    objparams: &ctx_params,
                    inst: Some(ci),
                };
                if let Some(ops) = ctx.find("link") {
                    if let ParamValue::String(s) = &ops.value {
                        let f = rxc_model::params::textprint(s, &ctx, eval);
                        let pf = doc
                            .pages
                            .get(pageno)
                            .and_then(|p| p.filename.clone())
                            .unwrap_or_default();
                        if f == b"%n" || f == b"%N" || f == pf.as_bytes() {
                            skip = true;
                        }
                    }
                }
                if skip {
                    continue;
                }
                if let Some(c) = pagelist.get_mut(pageno) {
                    *c = c.saturating_add(1);
                }
            }
            if ss != cschem
                && seen.insert(ss)
                && findsubschems_m(doc, ss, level + 1, pagelist, eval, seen) == -1
            {
                return -1;
            }
        } else if cobj.schemtype != FUNDAMENTAL
            && cobj.schemtype != TRIVIAL
            && seen.insert(ci.thisobject)
            && findsubschems_m(doc, ci.thisobject, level + 1, pagelist, eval, seen) == -1
        {
            return -1;
        }
    }
    0
}

/// `collectsubschems`: subcircuit pages get the top page's file name.
fn collectsubschems(doc: &mut Doc, toppage: usize, eval: &mut dyn ExprEval) {
    let mut loctop = toppage;
    let Some(mut cschem) = doc.pages.get(loctop).and_then(|p| p.object()) else {
        return;
    };
    if doc.obj(cschem).is_some_and(|o| o.schemtype == SECONDARY) {
        let Some(ss) = doc.obj(cschem).and_then(|o| o.symschem) else {
            return;
        };
        cschem = ss;
        let Some(p) = doc.is_page(cschem) else { return };
        loctop = p;
    }
    let mut pl = vec![0i16; doc.pages.len()];
    findsubschems(doc, cschem, 0, &mut pl, eval);
    let topname = doc.pages.get(loctop).and_then(|p| p.filename.clone());
    for (pageno, &c) in pl.iter().enumerate() {
        if pageno == loctop || c <= 0 {
            continue;
        }
        if let Some(p) = doc.pages.get_mut(pageno) {
            p.filename = topname.clone();
        }
    }
}

/// `filecmp` (exact or same base name in the same directory).
fn filecmp(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            if a == b {
                return true;
            }
            let (pa, ra) = rxc_model::path::split_dir(a);
            let (pb, rb) = rxc_model::path::split_dir(b);
            if ra != rb {
                return false;
            }
            match (std::fs::canonicalize(pa), std::fs::canonicalize(pb)) {
                (Ok(x), Ok(y)) => x == y,
                _ => false,
            }
        }
        _ => false,
    }
}

/// `pagetotals(page, TOTAL_PAGES)`
pub fn pagetotals_total(doc: &Doc, page: usize, eval: &mut dyn ExprEval) -> Vec<i16> {
    let n = doc.pages.len();
    let mut counts = vec![0i16; n];
    let mut icount = vec![0i16; n];
    let Some(pobj) = doc.pages.get(page).and_then(|p| p.object()) else {
        return counts;
    };
    findsubschems(doc, pobj, 0, &mut counts, eval);
    let pf = doc.pages.get(page).and_then(|p| p.filename.clone());
    for i in 0..n {
        let Some(p) = doc.pages.get(i) else { continue };
        let Some(o) = p.object().and_then(|o| doc.obj(o)) else {
            continue;
        };
        if o.parts.is_empty() {
            continue;
        }
        if (i == page || filecmp(p.filename.as_deref(), pf.as_deref())) && counts[i] == 0 {
            icount[i] += 1;
        }
    }
    for (i, ic) in icount.iter().enumerate() {
        if i != page && *ic > 0 {
            if let Some(o) = doc.pages.get(i).and_then(|p| p.object()) {
                findsubschems(doc, o, 0, &mut counts, eval);
            }
        }
    }
    for (c, ic) in counts.iter_mut().zip(icount.iter()) {
        if *ic > 0 {
            *c = c.saturating_add(1);
        }
    }
    counts
}

fn asctime_now() -> String {
    // A fixed-format date (refcheck masks it); computed from the system clock in UTC.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    let wd = (days + 4).rem_euclid(7);
    const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MO: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}\n",
        WD[wd as usize],
        MO[(mo - 1) as usize],
        d,
        h,
        m,
        s,
        y
    )
}

/// `savefile(CURRENT_PAGE)`: write the current page and the pages saved with it to
/// `outname`.
pub fn savefile(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    _mode: i32,
    outname: &str,
) -> Result<(), String> {
    let data = savefile_bytes(doc, env, eval)?;
    std::fs::write(outname, data).map_err(|e| format!("Can't open file {outname} for writing: {e}"))
}

/// `savefile(CURRENT_PAGE)` into memory.
pub fn savefile_bytes(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
) -> Result<Vec<u8>, String> {
    let page = doc.page;
    let fname = doc
        .pages
        .get(page)
        .and_then(|p| p.filename.clone())
        .unwrap_or_else(|| "Page 1".into());
    let fptr = rxc_model::path::basename(&fname).to_string();
    collectsubschems(doc, page, eval);
    let pagelist = pagetotals_total(doc, page, eval);
    let multipage = pagelist.iter().filter(|&&c| c > 0).count();
    if multipage == 0 {
        return Err("Panic:  could not find this page in page list!".into());
    }
    let mut out = Out::new();
    let pmode = doc.pages.get(page).map(|p| p.pmode).unwrap_or(0);
    let eps = multipage == 1 && pmode & 1 == 0;
    out.s("%!PS-Adobe-3.0");
    out.s(if eps { " EPSF-3.0\n" } else { "\n" });
    out.s(&format!("%%Title: {fptr}\n"));
    out.s(&format!(
        "%%Creator: XCircuit v{PROG_VERSION} rev {PROG_REVISION}\n"
    ));
    out.s(&format!("%%CreationDate: {}", asctime_now()));
    out.s(&format!("%%Pages: {multipage}\n"));
    if eps {
        let pg = doc.pages.get(page).cloned().unwrap_or_default();
        let bb = pg
            .object()
            .and_then(|o| doc.obj(o))
            .map(|o| o.bbox)
            .unwrap_or_default();
        let psscale = getpsscale(doc, pg.outscale, page);
        out.s(&format!(
            "%%BoundingBox: 68 68 {} {}\n",
            rxc_geom::to_int((bb.width as f32 * psscale) as f64)
                .wrapping_add(pg.margins.x as i32 + 4),
            rxc_geom::to_int((bb.height as f32 * psscale) as f64)
                .wrapping_add(pg.margins.y as i32 + 4)
        ));
    } else if doc.pages.first().is_some_and(|p| p.coordstyle == CM) {
        out.s("%%BoundingBox: 0 0 595 842\n");
    } else {
        out.s("%%BoundingBox: 0 0 612 792\n");
    }
    let mut used = vec![0u16; doc.fonts.len()];
    out.s("%%DocumentNeededResources: font ");
    let mut stc = 32i32;
    for (i, &c) in pagelist.iter().enumerate() {
        if c > 0 {
            if let Some(o) = doc.pages.get(i).and_then(|p| p.object()) {
                findfonts(doc, o, &mut used, 0, &mut std::collections::HashSet::new());
            }
        }
    }
    for (i, f) in doc.fonts.iter().enumerate() {
        if used.get(i).is_some_and(|u| u & 0x8000 != 0) && (f.flags & 0x8018) == 0 {
            stc += f.psname.len() as i32 + 1;
            if stc > OUTPUTWIDTH {
                stc = f.psname.len() as i32 + 11;
                out.s("\n%%+ font ");
            }
            out.s(&format!("{} ", f.psname));
        }
    }
    out.s("\n%%EndComments\n");
    let prolog = env.find("xcircps2.pro", "").ok_or("Can't open prolog.")?;
    let pro = read_file(&prolog)?;
    for line in pro.split_inclusive(|&c| c == b'\n') {
        if line.starts_with(b"%%EndProlog") {
            break;
        }
        out.b(line);
    }
    let nf = doc.fonts.len();
    for i in 0..nf {
        let enc = used.get(i).copied().unwrap_or(0) & 0xf80;
        let file = match enc {
            0x400 => Some("cyrillic.enc"),
            0x180 => Some("isolatin2.enc"),
            0x300 => Some("isolatin5.enc"),
            _ => None,
        };
        if let Some(f) = file {
            match env.find(f, "").map(|p| read_file(&p)) {
                Some(Ok(d)) => out.b(&d),
                _ => doc.msg("Warning:  Missing font encoding vectors."),
            }
        }
    }
    out.s("%%EndProlog\n");
    for (i, f) in doc.fonts.iter().enumerate() {
        let u = used.get(i).copied().unwrap_or(0);
        if (u & 0x032) == 0x032 {
            out.s(&format!("/{} /{} .167 fontslant\n\n", f.psname, f.family));
        }
        let encname = match u & 0xf80 {
            0x100 => Some("ISOLatin1Encoding"),
            0x400 => Some("ISO8859_5Encoding"),
            0x180 => Some("ISOLatin2Encoding"),
            0x300 => Some("ISOLatin5Encoding"),
            _ => None,
        };
        if let Some(en) = encname {
            let orig = doc
                .fonts
                .iter()
                .enumerate()
                .find(|(j, g)| {
                    *j != i && g.family == f.family && (g.flags & 0x03) == (f.flags & 0x03)
                })
                .map(|(_, g)| g.psname.clone())
                .unwrap_or_else(|| f.psname.clone());
            out.s(&format!("/{orig} findfont dup length dict begin\n"));
            out.s("{1 index /FID ne {def} {pop pop} ifelse} forall\n");
            out.s(&format!("/Encoding {en} def currentdict end\n"));
            out.s(&format!("/{} exch definefont pop\n\n", f.psname));
        }
    }
    out.s("% XCircuit output starts here.\n\n");
    out.s("%%BeginSetup\n\n");
    let mut sv = Saver {
        doc,
        eval,
        out,
        warn: Vec::new(),
        page,
    };
    crate::images::output_graphic_data(&mut sv.out.buf, sv.doc, &pagelist);
    let mut wrote = Vec::new();
    for (i, &c) in pagelist.iter().enumerate() {
        if c == 0 {
            continue;
        }
        if let Some(o) = sv.doc.pages.get(i).and_then(|p| p.object()) {
            sv.printrefobjects(o, &mut wrote);
        }
    }
    sv.out.s("\n%%EndSetup\n\n");
    let mut pn = 0;
    for (i, &c) in pagelist.iter().enumerate() {
        if c == 0 {
            continue;
        }
        if let Some(o) = sv.doc.pages.get(i).and_then(|p| p.object()) {
            pn += 1;
            sv.printpageobject(o, pn, i);
        }
        sv.out.s("\n");
    }
    sv.out.s("%%Trailer\n");
    sv.out.s("XCIRCsave restore\n");
    sv.out.s("%%EOF\n");
    let warn = std::mem::take(&mut sv.warn);
    let buf = std::mem::take(&mut sv.out.buf);
    for w in warn {
        sv.doc.msg(w);
    }
    Ok(buf)
}

/// `CompareTechnology`: does the object belong to `technology` (None = the user
/// technology: no prefix or an empty one)?
pub fn compare_technology(name: &str, technology: Option<&str>) -> bool {
    match name.find("::") {
        Some(p) => match technology {
            None => p == 0,
            Some(t) => &name[..p] == t,
        },
        None => technology.is_none(),
    }
}

/// `savetechnology`: a library file with every object of `technology` (and the objects
/// they depend on), plus "libinst" lines for virtual library instances.
pub fn savetechnology_bytes(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    technology: Option<&str>,
) -> Vec<u8> {
    let technology = match technology {
        Some("(user)") | Some("") => None,
        t => t,
    };
    let mut out = Out::new();
    out.s("%! PostScript set of library objects for XCircuit\n");
    out.s(&format!("%  Version: {}\n", doc.version));
    out.s(&format!(
        "%  Library name is: {}\n",
        technology.unwrap_or("(user)")
    ));
    out.s("%\n\n");
    let all: Vec<ObjId> = doc.libs.iter().flat_map(|l| l.objects.clone()).collect();
    for lo in all {
        let Some(o) = doc.obj(lo) else { continue };
        if !compare_technology(&o.name, technology) {
            continue;
        }
        let mut deps: Vec<ObjId> = Vec::new();
        for e in &o.parts {
            if let Kind::Instance(i) = &e.kind {
                if !deps.contains(&i.thisobject) {
                    deps.push(i.thisobject);
                }
            }
        }
        if !deps.is_empty() {
            let mut line = format!("% Depend {}", o.name);
            for d in deps {
                line.push(' ');
                line.push_str(doc.name(d));
            }
            out.s(&line);
            out.s("\n");
        }
    }
    out.s("\n% XCircuitLib library objects\n");
    // images used by the library objects
    let mut sv = Saver {
        doc,
        eval,
        out,
        warn: Vec::new(),
        page: 0,
    };
    let mut wrote: Vec<ObjId> = Vec::new();
    let nlibs = sv.doc.libs.len();
    for li in 0..nlibs {
        let n = sv.doc.libs.get(li).map(|l| l.instlist.len()).unwrap_or(0);
        for k in 0..n {
            let Some((mut inst, virt)) =
                sv.doc.libs.get(li).and_then(|l| l.instlist.get(k)).cloned()
            else {
                continue;
            };
            let name = sv.doc.name(inst.thisobject).to_string();
            if !compare_technology(&name, technology) {
                continue;
            }
            if !virt {
                sv.printobjects(inst.thisobject, &mut wrote, DEFAULTCOLOR, 0);
            } else {
                if inst.scale != 1.0 || inst.rotation != 0.0 {
                    sv.out.s(&format!(
                        "{} {} ",
                        fmt_wf(inst.scale as f64, 3, 3),
                        fmt_wf(inst.rotation as f64, 3, 3)
                    ));
                }
                sv.printparams(&mut inst, &[], 0);
                let vn = create_valid_psname(name.as_bytes(), false);
                sv.out.s("/");
                if technology.is_none() {
                    sv.out.s("::");
                }
                sv.out.b(&vn);
                sv.out.s(" libinst\n");
                let next_nonvirtual = sv
                    .doc
                    .libs
                    .get(li)
                    .and_then(|l| l.instlist.get(k + 1))
                    .is_some_and(|(_, v)| !v);
                if next_nonvirtual {
                    sv.out.s("\n");
                }
                if let Some(slot) = sv.doc.libs.get_mut(li).and_then(|l| l.instlist.get_mut(k)) {
                    slot.0 = inst;
                }
            }
        }
    }
    sv.out.s("\n% EndLib\n");
    let warn = std::mem::take(&mut sv.warn);
    let buf = std::mem::take(&mut sv.out.buf);
    for w in warn {
        sv.doc.msg(w);
    }
    buf
}
