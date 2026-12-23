// SPDX-License-Identifier: MIT
//! Selection by pointer and by area.
//!
//! Ported from xcircuit src/selection.c (recurse_select_element, recurselect,
//! genselectelement, pathselect, test_insideness, selectarea, areaelement, dcompare,
//! compareselection) and src/functions.c (closedistance).

use super::draw::wirelength;
use crate::Engine;
use rxc_geom::{find_dist, inv_transform_points, FPoint};
use rxc_model::params::{resolve_string, ExprEval, ParamCtx};
use rxc_model::*;

/// The selection chain of `recurselect(MODE_CONNECT)` and its push list.
pub(crate) type ConnectPick = (Vec<(ObjId, Vec<usize>)>, Vec<usize>);

const RANGE_NARROW: f32 = 11.5;
const RANGE_WIDE: f32 = 50.0;
/// Deepest instance nesting searched (guards against corrupt, cyclic hierarchies).
const MAX_DEPTH: usize = 64;

/// `test_insideness`: whether (tx, ty) is inside the quadrilateral `b`.
// Ported from xcircuit src/selection.c (test_insideness)
pub(crate) fn test_insideness(tx: i32, ty: i32, b: &[Point; 4]) -> bool {
    let mut stval = 0i64;
    for i in 0..4 {
        let p1 = b[i];
        let p2 = b[(i + 1) % 4];
        let stdir = (p2.x as i64 - p1.x as i64) * (ty as i64 - p1.y as i64)
            - (p2.y as i64 - p1.y as i64) * (tx as i64 - p1.x as i64);
        stval += stdir.signum();
    }
    stval.abs() == 4
}

fn quad(v: &[Point]) -> Option<[Point; 4]> {
    Some([*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?])
}

fn fpt(p: &FPoint) -> Point {
    Point::new(p.x as i16, p.y as i16)
}

/// `pathselect`: whether a polygon, arc or spline passes near `at`.
// Ported from xcircuit src/selection.c (pathselect)
fn pathselect(e: &Element, class: u16, range: f32, vscale: f32, at: Point) -> bool {
    let wirelim = 2.0 + range / (vscale + 0.05);
    let lim = (wirelim * wirelim) as i32 as i64;
    let tc = e.type_code();
    if tc & class == 0 {
        return false;
    }
    let mut newdist = i64::MAX;
    match &e.kind {
        Kind::Arc(a) => {
            let Some(first) = a.points.first().map(fpt) else {
                return false;
            };
            let mut n0 = first;
            for q in a.points.iter().skip(1) {
                let n1 = n0;
                n0 = fpt(q);
                newdist = find_dist(n0, n1, at);
                if newdist <= lim {
                    break;
                }
            }
            if a.style & UNCLOSED == 0 && newdist > lim {
                newdist = find_dist(n0, first, at);
            }
        }
        Kind::Spline(s) => {
            let Some(first) = s.points.first().map(fpt) else {
                return false;
            };
            let mut n0 = first;
            newdist = find_dist(s.ctrl[0], n0, at);
            if newdist > lim {
                for q in s.points.iter() {
                    let n1 = n0;
                    n0 = fpt(q);
                    newdist = find_dist(n0, n1, at);
                    if newdist <= lim {
                        break;
                    }
                }
                if newdist > lim {
                    newdist = find_dist(n0, s.ctrl[3], at);
                    if s.style & UNCLOSED == 0 && newdist > lim {
                        newdist = find_dist(s.ctrl[0], s.ctrl[3], at);
                    }
                }
            }
        }
        Kind::Polygon(p) => {
            let n = p.points.len();
            let mut cur = 0usize;
            while cur + 1 < n {
                if let (Some(a), Some(b)) = (p.points.get(cur), p.points.get(cur + 1)) {
                    newdist = find_dist(*a, *b, at);
                }
                if newdist <= lim {
                    break;
                }
                cur += 1;
            }
            if p.style & UNCLOSED == 0 && newdist > lim {
                if let (Some(a), Some(b)) = (p.points.get(cur), p.points.first()) {
                    newdist = find_dist(*a, *b, at);
                }
            }
        }
        _ => return false,
    }
    newdist <= lim
}

/// `closedistance`
fn closedistance(points: &[Point], p: Point) -> i32 {
    points
        .iter()
        .map(|q| wirelength(*q, p))
        .min()
        .unwrap_or(i32::MAX)
}

impl Engine {
    /// `select_element(class)` at `self.save`: add the element nearest the pointer
    /// (a negative class removes it instead). Repeated clicks on the same spot cycle
    /// through the elements found there.
    pub(crate) fn select_element(&mut self, class: i32, eval: &mut dyn ExprEval) -> bool {
        self.recurse_select_element(class, eval)
    }

    /// `select_add_element(class)`
    pub(crate) fn select_add_element(&mut self, class: i32, eval: &mut dyn ExprEval) -> bool {
        self.recurse_select_element(class, eval)
    }

    /// `recurse_select_element`
    // Ported from xcircuit src/selection.c (recurse_select_element)
    fn recurse_select_element(&mut self, class: i32, eval: &mut dyn ExprEval) -> bool {
        if !self.hierstack.is_empty() {
            self.unselect_all();
        }
        let unselect = class < 0;
        let class = class.unsigned_abs().min(u16::MAX as u32) as u16;
        let Some(obj) = self.top_obj() else {
            return false;
        };
        let at = self.save;
        let mut rsel = self.recurselect(obj, None, class, false, at, 0, true, eval);
        if rsel.is_empty() {
            self.tool.saveselect.clear();
            return false;
        }
        // Order polygons by distance to the pointer (the closest last), as `dcompare`.
        let dist = |e: &Engine, i: usize| -> Option<i32> {
            match e.doc.obj(obj).and_then(|o| o.parts.get(i)).map(|x| &x.kind) {
                Some(Kind::Polygon(p)) => Some(closedistance(&p.points, at)),
                _ => None,
            }
        };
        for k in 1..rsel.len() {
            let mut j = k;
            while j > 0 {
                let (Some(&a), Some(&b)) = (rsel.get(j - 1), rsel.get(j)) else {
                    break;
                };
                match (dist(self, a), dist(self, b)) {
                    (Some(da), Some(db)) if da < db => rsel.swap(j - 1, j),
                    _ => break,
                }
                j -= 1;
            }
        }
        let mut sorted = rsel.clone();
        sorted.sort_unstable();
        let mut prev = self.tool.saveselect.clone();
        prev.sort_unstable();
        if sorted == prev {
            self.tool.pick = self.tool.pick.wrapping_add(1);
        } else {
            self.tool.pick = 0;
        }
        let localpick = self.tool.pick % rsel.len();
        let mut changed = false;
        if unselect {
            let mut found: Option<(usize, usize)> = None;
            let mut k = 0usize;
            'outer: for (i, r) in rsel.iter().enumerate() {
                for (j, s) in self.sel.iter().enumerate() {
                    if s == r {
                        found = Some((i, j));
                        k += 1;
                        if k == localpick {
                            break 'outer;
                        }
                    }
                }
            }
            if let Some((_, j)) = found {
                self.sel.remove(j);
                changed = true;
            }
        } else {
            let mut ilast = None;
            let mut k = 0usize;
            for (i, r) in rsel.iter().enumerate() {
                if !self.sel.contains(r) {
                    ilast = Some(i);
                    k += 1;
                    if k == localpick {
                        break;
                    }
                }
            }
            if let Some(i) = ilast.and_then(|i| rsel.get(i)) {
                self.sel.push(*i);
                self.save = self.snap(self.save);
                changed = true;
            }
        }
        self.tool.saveselect = rsel;
        changed
    }

    /// `recurselect`: the parts of `obj` near `at`; with `recurse`, an instance counts
    /// only if something inside it is near (searched with the wide range), otherwise
    /// its bounding box decides (`genselectelement`).
    // Ported from xcircuit src/selection.c (recurselect, genselectelement)
    #[allow(clippy::too_many_arguments)]
    fn recurselect(
        &mut self,
        obj: ObjId,
        inst: Option<&Instance>,
        class: u16,
        wide: bool,
        at: Point,
        depth: usize,
        recurse: bool,
        eval: &mut dyn ExprEval,
    ) -> Vec<usize> {
        if depth > MAX_DEPTH {
            return Vec::new();
        }
        let class = class & self.settings.filter;
        let range = if wide { RANGE_WIDE } else { RANGE_NARROW };
        let vscale = self.view_scale();
        let filter = self.settings.filter;
        let Some(o) = self.doc.obj(obj) else {
            return Vec::new();
        };
        let parts = o.parts.clone();
        let params = o.params.clone();
        let mut out = Vec::new();
        for (i, e) in parts.iter().enumerate() {
            if e.flags & SELECT_HIDE != 0 {
                continue;
            }
            let tc = e.type_code();
            if tc & class == 0 {
                continue;
            }
            let selected = match &e.kind {
                Kind::Polygon(_) | Kind::Arc(_) | Kind::Spline(_) => {
                    pathselect(e, class & filter, range, vscale, at)
                }
                Kind::Label(l) => {
                    if !matches!(l.string.first(), Some(StringPart::Font(_))) {
                        continue;
                    }
                    let ctx = ParamCtx {
                        objparams: &params,
                        inst,
                    };
                    let b = rxc_text::bbox::labelbbox(&self.doc, l, &ctx, eval);
                    match quad(&b) {
                        Some(q) if q[0] != q[1] => test_insideness(at.x as i32, at.y as i32, &q),
                        _ => false,
                    }
                }
                Kind::Graphic(g) => quad(&rxc_text::bbox::graphicbbox(&self.doc, g))
                    .is_some_and(|q| test_insideness(at.x as i32, at.y as i32, &q)),
                Kind::Path(p) => p
                    .parts
                    .iter()
                    .any(|q| pathselect(q, (SPLINE | ARC | POLYGON) & filter, range, vscale, at)),
                Kind::Instance(x) => {
                    let near = quad(&rxc_text::bbox::objinstbbox(x, range as i32))
                        .is_some_and(|q| test_insideness(at.x as i32, at.y as i32, &q));
                    near && (!recurse || {
                        let inner = inv_transform_points(&[at], x.position, x.scale, x.rotation)
                            .first()
                            .copied()
                            .unwrap_or(at);
                        !self
                            .recurselect(
                                x.thisobject,
                                Some(x),
                                crate::ALL_TYPES,
                                true,
                                inner,
                                depth + 1,
                                true,
                                eval,
                            )
                            .is_empty()
                    })
                }
            };
            if selected {
                out.push(i);
            }
        }
        out
    }

    /// `recurselect(class, MODE_CONNECT, ...)`: the elements near `at` through the
    /// hierarchy, as the chain of selection lists the C function builds (this object's
    /// list first, then the lists found inside its instances), and the push list of
    /// instance indices it leaves (the last instance examined decides, as in C).
    // Ported from xcircuit src/selection.c (recurselect)
    pub(crate) fn connect_select(
        &mut self,
        obj: ObjId,
        inst: Option<&Instance>,
        class: u16,
        at: Point,
        depth: usize,
        eval: &mut dyn ExprEval,
    ) -> Option<ConnectPick> {
        if depth > MAX_DEPTH {
            return None;
        }
        let hits = self.recurselect(obj, inst, class, false, at, depth, false, eval);
        if hits.is_empty() {
            return None;
        }
        let mut keep = Vec::new();
        let mut rest = Vec::new();
        let mut push: Vec<usize> = Vec::new();
        for &i in &hits {
            let x = match self
                .doc
                .obj(obj)
                .and_then(|o| o.parts.get(i))
                .map(|e| &e.kind)
            {
                Some(Kind::Instance(x)) => x.clone(),
                _ => {
                    keep.push(i);
                    continue;
                }
            };
            let inner = inv_transform_points(&[at], x.position, x.scale, x.rotation)
                .first()
                .copied()
                .unwrap_or(at);
            match self.connect_select(
                x.thisobject,
                Some(&x),
                crate::ALL_TYPES,
                inner,
                depth + 1,
                eval,
            ) {
                None => push.clear(),
                Some((c, p)) => {
                    keep.push(i);
                    rest.extend(c);
                    push = std::iter::once(i).chain(p).collect();
                }
            }
        }
        if keep.is_empty() {
            return None;
        }
        let mut chain = vec![(obj, keep)];
        chain.extend(rest);
        Some((chain, push))
    }

    /// `selectarea`: select the elements of `obj` inside the box (at level 0, `obj` is
    /// the current object and the elements are added to the selection; deeper levels
    /// only report whether anything is inside). As in XCircuit, the points of wires
    /// and splines inside the box are remembered (`addcycle`): editing the selection
    /// moves only those points. A single selected label keeps the characters inside
    /// the box as the text selection (`textend`..`textpos`).
    // Ported from xcircuit src/selection.c (selectarea, areaelement)
    pub(crate) fn selectarea(
        &mut self,
        obj: ObjId,
        boxpts: &[Point; 4],
        level: usize,
        eval: &mut dyn ExprEval,
    ) -> bool {
        if level > MAX_DEPTH {
            return false;
        }
        if level == 0 {
            self.textpos = 0;
            self.textend = 0;
        }
        let filter = self.settings.filter;
        let Some(o) = self.doc.obj(obj) else {
            return false;
        };
        let parts = o.parts.clone();
        let params = o.params.clone();
        let t = self.top;
        let topinst = self.instance(t);
        let inside = |p: Point| test_insideness(p.x as i32, p.y as i32, boxpts);
        let mut any = false;
        for (i, e) in parts.iter().enumerate() {
            if e.type_code() & filter == 0 {
                continue;
            }
            let mut cycles: Vec<Vec<super::Cyc>> = Vec::new();
            let selected = match &e.kind {
                Kind::Instance(x) => {
                    let nb = inv_transform_points(boxpts, x.position, x.scale, x.rotation);
                    match quad(&nb) {
                        Some(q) => self.selectarea(x.thisobject, &q, level + 1, eval),
                        None => false,
                    }
                }
                Kind::Graphic(g) => inside(g.position),
                Kind::Label(l) => {
                    if !matches!(l.string.first(), Some(StringPart::Font(_)))
                        || (level > 0 && l.pin != 0)
                    {
                        false
                    } else {
                        let ctx = ParamCtx {
                            objparams: &params,
                            inst: topinst.as_ref(),
                        };
                        match label_in_area(&self.doc, l, &ctx, boxpts, eval) {
                            Some((te, tp)) => {
                                self.textend = te;
                                if let Some(tp) = tp {
                                    self.textpos = tp;
                                }
                                true
                            }
                            None => false,
                        }
                    }
                }
                Kind::Path(p) => {
                    let mut sel = false;
                    for q in &p.parts {
                        let mut c = Vec::new();
                        if areaelement(q, &inside, &mut c) {
                            sel = true;
                        }
                        cycles.push(c);
                    }
                    sel
                }
                _ => {
                    let mut c = Vec::new();
                    let r = areaelement(e, &inside, &mut c);
                    cycles.push(c);
                    r
                }
            };
            if level > 0 && selected {
                return true;
            }
            if selected {
                any = true;
                if !self.sel.contains(&i) {
                    self.sel.push(i);
                    if cycles.iter().any(|c| !c.is_empty()) {
                        self.tool.selcycles.insert(i, cycles);
                    }
                }
            }
        }
        if level == 0 {
            // none or more than one label: no text selection
            let one_label = self.sel.len() == 1
                && self
                    .sel
                    .first()
                    .and_then(|&i| parts.get(i))
                    .is_some_and(|e| e.type_code() == LABEL);
            if !one_label {
                self.textpos = 0;
                self.textend = 0;
            }
        }
        level == 0 && any
    }
}

/// `areaelement`: arcs by their center, polygons and splines by any (end) point; the
/// points inside are added to `cyc` (`addcycle`).
fn areaelement(e: &Element, inside: &dyn Fn(Point) -> bool, cyc: &mut Vec<super::Cyc>) -> bool {
    match &e.kind {
        Kind::Arc(a) => inside(a.position),
        Kind::Polygon(p) => {
            let mut sel = false;
            for (k, q) in p.points.iter().enumerate() {
                if inside(*q) {
                    sel = true;
                    super::draw::addcycle(cyc, k.min(i16::MAX as usize) as i16, 0);
                }
            }
            sel
        }
        Kind::Spline(s) => {
            let mut sel = false;
            for k in [0usize, 3] {
                if s.ctrl.get(k).is_some_and(|q| inside(*q)) {
                    sel = true;
                    super::draw::addcycle(cyc, k as i16, 0);
                }
            }
            sel
        }
        _ => false,
    }
}

/// The label part of `selectarea`: a label is inside if the center of any of its
/// characters is. Returns the text selection: (`textend`, `textpos` if the selected
/// characters end before the end of the string).
// Ported from xcircuit src/selection.c (selectarea: LABEL)
fn label_in_area(
    doc: &Doc,
    l: &Label,
    ctx: &ParamCtx<'_>,
    boxpts: &[Point; 4],
    eval: &mut dyn ExprEval,
) -> Option<(usize, Option<usize>)> {
    let nb = inv_transform_points(boxpts, l.position, l.scale, l.rotation);
    let mut q = quad(&nb)?;
    if l.pin != 0 {
        for p in q.iter_mut() {
            rxc_text::bbox::pinadjust(l.anchor, p, -1);
        }
    }
    let parts = resolve_string(&l.string, ctx, false, eval);
    let full = rxc_text::ulength_parts(doc, &parts);
    let (pad, _) = super::text::line_padding(doc, &parts, 0);
    let adjx = if l.anchor & NOTLEFT != 0 {
        if l.anchor & RIGHT != 0 {
            full.maxwidth
        } else {
            full.maxwidth >> 1
        }
    } else {
        0
    };
    let adjy = if l.anchor & NOTBOTTOM != 0 {
        if l.anchor & TOP != 0 {
            full.ascent as i32
        } else {
            (full.ascent as i32 + full.base as i32) >> 1
        }
    } else {
        full.base as i32
    };
    let mut j = 0usize;
    let mut tmpl2 = 0i32;
    let mut state = 0;
    let mut textend = 0usize;
    let mut textpos = None;
    let mut last = full;
    'outer: for p in &parts {
        let n = match p {
            StringPart::Text(b) => b.len(),
            _ => {
                j += 1;
                continue;
            }
        };
        for _ in 0..n.min(4096) {
            let tmpl1 = tmpl2;
            let ext = rxc_text::ulength_parts_stop(doc, &parts, j as i32 + 1);
            last = ext;
            tmpl2 = ext.maxwidth;
            let (_, line) = super::text::line_padding(doc, &parts, j as i32 + 1);
            let padding = super::text::justify_padding(l.anchor, &pad, line);
            let x = ((tmpl1 + tmpl2) >> 1) - adjx + padding;
            let y = (ext.base as i32 + (BASELINE >> 1)) - adjy;
            let isect = test_insideness(x, y, &q);
            if state == 0 {
                if isect {
                    state = 1;
                    textend = j;
                }
            } else if !isect {
                textpos = Some(j);
                state = 2;
                break 'outer;
            }
            j += 1;
        }
    }
    if state == 1 {
        // the selection goes to the end of the string
        textpos = Some(j);
    }
    if state > 0 {
        return Some((textend, textpos));
    }
    // An empty label (all its parameters empty) is inside if its position is.
    if pad.is_none() && last.width == 0 && test_insideness(0, 0, &q) {
        return Some((1, None));
    }
    None
}
