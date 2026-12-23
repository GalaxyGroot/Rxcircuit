// SPDX-License-Identifier: MIT
//! Element and object bounding boxes. Ported from xcircuit src/functions.c (calcextents,
//! objinstbbox, labelbbox, graphicbbox, calcbboxsingle, calcbboxinst, calcbboxvalues,
//! toplevelwidth, toplevelheight, extendschembbox, pinadjust).

use crate::ulength;
use rxc_geom::{transform_points, Extents};
use rxc_model::params::{opsubstitute, ExprEval, ParamCtx};
use rxc_model::*;

/// `pinadjust` on one point (dir > 0 adds the pad offset).
pub fn pinadjust(anchor: u16, p: &mut Point, dir: i32) {
    let dely = if anchor & NOTBOTTOM != 0 {
        if anchor & TOP != 0 {
            -PADSPACE
        } else {
            0
        }
    } else {
        PADSPACE
    };
    let delx = if anchor & NOTLEFT != 0 {
        if anchor & RIGHT != 0 {
            -PADSPACE
        } else {
            0
        }
    } else {
        PADSPACE
    };
    if dir > 0 {
        p.x = (p.x as i32 + delx) as i16;
        p.y = (p.y as i32 + dely) as i16;
    } else {
        p.x = (p.x as i32 - delx) as i16;
        p.y = (p.y as i32 - dely) as i16;
    }
}

/// `labelbbox`: the 4 corners of a label in its parent's coordinates.
pub fn labelbbox(doc: &Doc, l: &Label, ctx: &ParamCtx<'_>, eval: &mut dyn ExprEval) -> Vec<Point> {
    let t = ulength(doc, l, ctx, eval);
    let mw = t.maxwidth;
    let x0 = if l.anchor & NOTLEFT != 0 {
        if l.anchor & RIGHT != 0 {
            mw.wrapping_neg()
        } else {
            mw.wrapping_neg() / 2
        }
    } else {
        0
    } as i16;
    let x2 = (x0 as i32).wrapping_add(mw) as i16;
    let y0 = ((if l.anchor & NOTBOTTOM != 0 {
        if l.anchor & TOP != 0 {
            -(t.ascent as i32)
        } else {
            -(t.ascent as i32 + t.base as i32) / 2
        }
    } else {
        -(t.base as i32)
    }) + t.descent as i32) as i16;
    let y1 = (y0 as i32 + t.ascent as i32 - t.descent as i32) as i16;
    let mut pts = [
        Point::new(x0, y0),
        Point::new(x0, y1),
        Point::new(x2, y1),
        Point::new(x2, y0),
    ];
    if l.pin != 0 {
        for p in pts.iter_mut() {
            pinadjust(l.anchor, p, 1);
        }
    }
    transform_points(&pts, l.position, l.scale, l.rotation)
}

/// `objinstbbox`
pub fn objinstbbox(i: &Instance, extend: i32) -> Vec<Point> {
    let b = i.bbox;
    let llx = (b.lowerleft.x as i32 - extend) as i16;
    let lly = (b.lowerleft.y as i32 - extend) as i16;
    let urx = (b.lowerleft.x as i32 + b.width as i32 + extend) as i16;
    let ury = (b.lowerleft.y as i32 + b.height as i32 + extend) as i16;
    let pts = [
        Point::new(llx, lly),
        Point::new(llx, ury),
        Point::new(urx, ury),
        Point::new(urx, lly),
    ];
    transform_points(&pts, i.position, i.scale, i.rotation)
}

/// `graphicbbox`
pub fn graphicbbox(doc: &Doc, g: &Graphic) -> Vec<Point> {
    let (w, h) = doc
        .images
        .get(g.image)
        .map(|im| (im.width as i32, im.height as i32))
        .unwrap_or((0, 0));
    let hw = (w >> 1) as i16;
    let hh = (h >> 1) as i16;
    let pts = [
        Point::new(-hw, -hh),
        Point::new(hw, -hh),
        Point::new(hw, hh),
        Point::new(-hw, hh),
    ];
    transform_points(&pts, g.position, g.scale, g.rotation)
}

/// `calcextents` (polygons, splines, arcs)
pub fn calcextents(e: &Element, ext: &mut Extents) {
    match &e.kind {
        Kind::Polygon(p) => ext.add_all(&p.points),
        Kind::Spline(s) => {
            ext.add(s.ctrl[0]);
            ext.add(s.ctrl[3]);
            for q in &s.points {
                ext.add(Point::new(
                    rxc_geom::to_short(q.x as f64),
                    rxc_geom::to_short(q.y as f64),
                ));
            }
        }
        Kind::Arc(a) => {
            for q in &a.points {
                ext.add(Point::new(
                    rxc_geom::to_short(q.x as f64),
                    rxc_geom::to_short(q.y as f64),
                ));
            }
        }
        _ => {}
    }
}

/// `calcbboxsingle`
pub fn calcbboxsingle(
    doc: &Doc,
    e: &Element,
    ctx: &ParamCtx<'_>,
    ext: &mut Extents,
    eval: &mut dyn ExprEval,
) {
    match &e.kind {
        Kind::Instance(i) => ext.add_all(&objinstbbox(i, 0)),
        Kind::Label(l) => {
            if l.pin != 0 {
                ext.add(l.position);
            }
            ext.add_all(&labelbbox(doc, l, ctx, eval));
        }
        Kind::Graphic(g) => ext.add_all(&graphicbbox(doc, g)),
        Kind::Path(p) => {
            for q in &p.parts {
                calcextents(q, ext);
            }
        }
        _ => calcextents(e, ext),
    }
}

/// `has_param`
pub fn has_param(e: &Element) -> bool {
    if let Kind::Label(l) = &e.kind {
        if l.string
            .iter()
            .any(|p| matches!(p, StringPart::ParamStart(_)))
        {
            return true;
        }
    }
    !e.passed.is_empty()
}

fn is_hidden_pin(e: &Element) -> bool {
    matches!(&e.kind, Kind::Label(l) if l.pin != 0 && l.anchor & PINVISIBLE == 0)
}

fn is_clipmask(e: &Element) -> bool {
    matches!(
        e.kind,
        Kind::Polygon(_) | Kind::Spline(_) | Kind::Arc(_) | Kind::Path(_)
    ) && e.style().is_some_and(|s| s & CLIPMASK != 0)
}

/// `calcbboxinst`: an instance's bounding box (the object's base box plus parameterized
/// elements with this instance's values), and its `schembbox` from hidden pins.
pub fn calcbboxinst(doc: &mut Doc, inst: &mut Instance, eval: &mut dyn ExprEval) {
    let obj = inst.thisobject;
    let Some(o) = doc.obj(obj) else { return };
    let mut ext = Extents {
        llx: o.bbox.lowerleft.x,
        lly: o.bbox.lowerleft.y,
        urx: (o.bbox.lowerleft.x as i32 + o.bbox.width as i32) as i16,
        ury: (o.bbox.lowerleft.y as i32 + o.bbox.height as i32) as i16,
    };
    let mut pext = Extents::empty();
    let mut hasschembbox = false;
    let mut didparamsubs = false;
    let n = o.parts.len();
    let mut i = 0;
    while i < n {
        let Some(e) = doc.obj(obj).and_then(|o| o.parts.get(i)).cloned() else {
            break;
        };
        if is_hidden_pin(&e) {
            hasschembbox = true;
            let params = doc.obj(obj).map(|o| o.params.clone()).unwrap_or_default();
            let ctx = ParamCtx {
                objparams: &params,
                inst: Some(inst),
            };
            calcbboxsingle(doc, &e, &ctx, &mut pext, eval);
            i += 1;
            continue;
        }
        let mut e = e;
        if has_param(&e) {
            if !didparamsubs {
                opsubstitute(doc, obj, Some(inst), eval);
                didparamsubs = true;
                if let Some(ne) = doc.obj(obj).and_then(|o| o.parts.get(i)).cloned() {
                    e = ne;
                }
            }
            let params = doc.obj(obj).map(|o| o.params.clone()).unwrap_or_default();
            let ctx = ParamCtx {
                objparams: &params,
                inst: Some(inst),
            };
            calcbboxsingle(doc, &e, &ctx, &mut ext, eval);
        }
        if is_clipmask(&e) {
            i += 1;
        }
        i += 1;
    }
    inst.bbox = ext.to_bbox_raw();
    inst.schembbox = if hasschembbox {
        Some(pext.to_bbox_raw())
    } else {
        None
    };
}

trait RawBBox {
    fn to_bbox_raw(&self) -> BBox;
}

impl RawBBox for Extents {
    /// Width/height as C computes them (`urx - llx` stored in an unsigned short).
    fn to_bbox_raw(&self) -> BBox {
        BBox {
            lowerleft: Point::new(self.llx, self.lly),
            width: (self.urx as i32 - self.llx as i32) as u16,
            height: (self.ury as i32 - self.lly as i32) as u16,
        }
    }
}

/// `calcbboxvalues(inst, NULL)`: recompute the object's base bounding box (elements
/// without parameters), then the instance box.
pub fn calcbboxvalues_inst(doc: &mut Doc, inst: &mut Instance, eval: &mut dyn ExprEval) {
    let obj = inst.thisobject;
    let Some(o) = doc.obj(obj) else { return };
    if o.parts.is_empty() {
        return;
    }
    let noparams = o.params.is_empty();
    let parts = o.parts.clone();
    let params = o.params.clone();
    let mut ext = Extents::empty();
    let mut i = 0;
    while i < parts.len() {
        let Some(e) = parts.get(i) else { break };
        if noparams || !has_param(e) {
            if is_hidden_pin(e) {
                i += 1;
                continue;
            }
            let ctx = ParamCtx {
                objparams: &params,
                inst: Some(inst),
            };
            calcbboxsingle(doc, e, &ctx, &mut ext, eval);
            if is_clipmask(e) {
                i += 1;
            }
        }
        i += 1;
    }
    if ext.llx <= ext.urx && ext.lly <= ext.ury {
        if let Some(o) = doc.obj_mut(obj) {
            o.bbox = ext.to_bbox_raw();
        }
    }
    calcbboxinst(doc, inst, eval);
}

/// `calcbboxvalues` for an object, using a default instance (library objects).
pub fn calcbboxvalues(doc: &mut Doc, obj: ObjId, eval: &mut dyn ExprEval) {
    let mut inst = Instance {
        style: LINE_INVARIANT,
        position: Point::default(),
        rotation: 0.0,
        scale: 1.0,
        thisobject: obj,
        params: Vec::new(),
        bbox: BBox::default(),
        schembbox: None,
    };
    calcbboxvalues_inst(doc, &mut inst, eval);
}

/// `calcbbox(pageinst)` for page `pg`.
pub fn calcbbox_page(doc: &mut Doc, pg: usize, eval: &mut dyn ExprEval) {
    let Some(mut inst) = doc.pages.get_mut(pg).and_then(|p| p.pageinst.take()) else {
        return;
    };
    calcbboxvalues_inst(doc, &mut inst, eval);
    if let Some(p) = doc.pages.get_mut(pg) {
        p.pageinst = Some(inst);
    }
}

/// `toplevelwidth`: (width, llx) including the schematic pin box.
pub fn toplevelwidth(i: &Instance) -> (i32, i16) {
    match &i.schembbox {
        None => (i.bbox.width as i32, i.bbox.lowerleft.x),
        Some(s) => {
            let mut origin = i.bbox.lowerleft.x;
            let mut corner = (origin as i32 + i.bbox.width as i32) as i16;
            let llx = s.lowerleft.x;
            let urx = (llx as i32 + s.width as i32) as i16;
            for v in [llx, urx] {
                if v < origin {
                    origin = v;
                }
                if v > corner {
                    corner = v;
                }
            }
            (corner as i32 - origin as i32, origin)
        }
    }
}

/// `toplevelheight`: (height, lly) including the schematic pin box.
pub fn toplevelheight(i: &Instance) -> (i32, i16) {
    match &i.schembbox {
        None => (i.bbox.height as i32, i.bbox.lowerleft.y),
        Some(s) => {
            let mut origin = i.bbox.lowerleft.y;
            let mut corner = (origin as i32 + i.bbox.height as i32) as i16;
            let lly = s.lowerleft.y;
            let ury = (lly as i32 + s.height as i32) as i16;
            for v in [lly, ury] {
                if v < origin {
                    origin = v;
                }
                if v > corner {
                    corner = v;
                }
            }
            (corner as i32 - origin as i32, origin)
        }
    }
}

fn bboxcalc(v: i16, lo: &mut i16, hi: &mut i16) {
    if v < *lo {
        *lo = v;
    }
    if v > *hi {
        *hi = v;
    }
}

/// `extendschembbox`
pub fn extendschembbox(i: &Instance, origin: &mut Point, corner: &mut Point) {
    let Some(s) = &i.schembbox else { return };
    let llx = s.lowerleft.x;
    let lly = s.lowerleft.y;
    let urx = (llx as i32 + s.width as i32) as i16;
    let ury = (lly as i32 + s.height as i32) as i16;
    bboxcalc(llx, &mut origin.x, &mut corner.x);
    bboxcalc(lly, &mut origin.y, &mut corner.y);
    bboxcalc(urx, &mut origin.x, &mut corner.x);
    bboxcalc(ury, &mut origin.y, &mut corner.y);
}
