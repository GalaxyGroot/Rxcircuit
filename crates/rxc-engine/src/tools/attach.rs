// SPDX-License-Identifier: MIT
// Ported from xcircuit src/events.c (attach_to, findattach, findwirex, placeselects), src/functions.c (findsplinemin, findsplinepos) and src/selection.c (label_connect_cycles, inst_connect_cycles, select_connected_pins)
//! Attachment: snapping the point being drawn or the elements being moved onto another
//! element (the "Attach" function, `areawin->attachto`), and pin attachment (wires
//! connected to the pins of moved instances and pin labels follow them,
//! `areawin->pinattach`).

use super::draw::{closepoint, manhattanize, wirelength};
use crate::Engine;
use rxc_geom::{find_dist, sq_wire_len, transform_points, FPoint, INTSEGS};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// `INVRFAC` (180 / pi).
const INVRFAC: f64 = 57.295779513;

/// `findwirex`: the point of segment `e1`-`e2` nearest `u` and the rotation normal to it.
// Ported from xcircuit src/events.c (findwirex)
fn findwirex(e1: Point, e2: Point, u: Point) -> (Point, f32) {
    let xsq = sq_wire_len(e1, e2);
    let ysq = sq_wire_len(e1, u);
    let zsq = sq_wire_len(e2, u);
    let mut frac = if xsq == 0 {
        0.0
    } else {
        0.5 + (ysq - zsq) as f32 / (xsq << 1) as f32
    };
    frac = frac.clamp(0.0, 1.0);
    let p = Point::new(
        (e1.x as i32 + ((e2.x as i32 - e1.x as i32) as f32 * frac) as i32) as i16,
        (e1.y as i32 + ((e2.y as i32 - e1.y as i32) as f32 * frac) as i32) as i16,
    );
    let rot = (180.0
        + INVRFAC * ((e1.x as i32 - e2.x as i32) as f64).atan2((e1.y as i32 - e2.y as i32) as f64))
        as f32;
    (p, rot)
}

fn fpos(s: &Spline, t: f32) -> FPoint {
    let (ax, bx, cx, ay, by, cy) = rxc_geom::spline_coeffs(&s.ctrl);
    let (tsq, tcb) = (t * t, t * t * t);
    FPoint {
        x: ax * tcb + bx * tsq + cx * t + s.ctrl[0].x as f32,
        y: ay * tcb + by * tsq + cy * t + s.ctrl[0].y as f32,
    }
}

fn fsq(a: &FPoint, b: &FPoint) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    dx * dx + dy * dy
}

/// `findsplinemin`: the spline parameter nearest `u`.
// Ported from xcircuit src/functions.c (findsplinemin)
fn findsplinemin(s: &Spline, u: Point) -> f32 {
    let fl = FPoint {
        x: u.x as f32,
        y: u.y as f32,
    };
    let mut minval = 1_000_000f32;
    let mut ival = 0usize;
    for (k, p) in s.points.iter().enumerate() {
        let d = fsq(p, &fl);
        if d < minval {
            minval = d;
            ival = k;
        }
    }
    let mut tval = (ival + 1) as f32 / (INTSEGS + 1) as f32;
    let mut hval = 0.5 / (INTSEGS + 1) as f32;
    for _ in 0..5 {
        tval += hval;
        let d = fsq(&fpos(s, tval), &fl);
        if d < minval {
            minval = d;
        } else {
            tval -= hval * 2.0;
            let d = fsq(&fpos(s, tval), &fl);
            if d < minval {
                minval = d;
            } else {
                tval += hval;
            }
        }
        hval /= 2.0;
    }
    if tval < 0.1 {
        if (sq_wire_len(s.ctrl[0], u) as f32) < minval {
            tval = 0.0;
        }
    } else if tval > 0.9 && (sq_wire_len(s.ctrl[3], u) as f32) < minval {
        tval = 1.0;
    }
    tval
}

/// `findsplinepos`: the point at parameter `t` and the rotation of the curve there.
// Ported from xcircuit src/functions.c (findsplinepos)
fn findsplinepos(s: &Spline, t: f32) -> (Point, f32) {
    let (ax, bx, cx, ay, by, cy) = rxc_geom::spline_coeffs(&s.ctrl);
    let (tsq, tcb) = (t * t, t * t * t);
    let p = Point::new(
        (ax * tcb + bx * tsq + cx * t + s.ctrl[0].x as f32) as i16,
        (ay * tcb + by * tsq + cy * t + s.ctrl[0].y as f32) as i16,
    );
    let dxdt = (3.0 * ax * tsq + 2.0 * bx * t + cx) as f64;
    let dydt = (3.0 * ay * tsq + 2.0 * by * t + cy) as f64;
    let mut rot = (INVRFAC * dxdt.atan2(dydt)) as f32;
    if rot < 0.0 {
        rot += 360.0;
    }
    (p, rot)
}

impl Engine {
    /// `findattach`: the point of the attach-to element nearest `u`, and the rotation
    /// an attached instance or label takes there (`rot` when the element gives none).
    // Ported from xcircuit src/events.c (findattach)
    pub(crate) fn findattach(&self, u: Point, rot: f32) -> Option<(Point, f32)> {
        let i = self.tool.attachto?;
        let e = self.part_ref(i)?;
        Some(match &e.kind {
            Kind::Arc(a) => {
                let r = (a.radius as i32).abs() as f64;
                let mut tmpang = ((u.y as i32 - a.position.y as i32) as f64 * r)
                    .atan2((u.x as i32 - a.position.x as i32) as f64 * a.yaxis as f64);
                let mut tmpdeg = (tmpang * INVRFAC) as f32;
                if tmpdeg < 0.0 {
                    tmpdeg += 360.0;
                }
                let (a1, a2) = (a.angle1, a.angle2);
                if (a2 > 360.0 && tmpdeg > a2 - 360.0 && tmpdeg < a1)
                    || (a1 < 0.0 && tmpdeg > a2 && tmpdeg < a1 + 360.0)
                    || (a1 >= 0.0 && a2 <= 360.0 && (tmpdeg > a2 || tmpdeg < a1))
                {
                    let mut t1 = a1 - tmpdeg;
                    let mut t2 = tmpdeg - a2;
                    if t1 < 0.0 {
                        t1 += 360.0;
                    }
                    if t2 < 0.0 {
                        t2 += 360.0;
                    }
                    if a.style & UNCLOSED == 0 {
                        // a closed arc: attach to the line between its endpoints
                        let end = |ang: f32| {
                            let t = ang as f64 / INVRFAC;
                            Point::new(
                                (a.position.x as f64 + r * t.cos()) as i16,
                                (a.position.y as f64 + a.yaxis as f64 * t.sin()) as i16,
                            )
                        };
                        return Some(findwirex(end(a1), end(a2), u));
                    }
                    tmpang = (if t1 < t2 { a1 } else { a2 }) as f64 / INVRFAC;
                }
                let p = Point::new(
                    (a.position.x as f64 + r * tmpang.cos()) as i16,
                    (a.position.y as f64 + a.yaxis as f64 * tmpang.sin()) as i16,
                );
                let mut rr = (90.0 - INVRFAC * tmpang) as f32;
                if rr < 0.0 {
                    rr += 360.0;
                }
                (p, rr)
            }
            Kind::Spline(s) => {
                let t = findsplinemin(s, u);
                findsplinepos(s, t)
            }
            Kind::Instance(x) => {
                let refp = |p: Point| {
                    transform_points(&[p], x.position, x.scale, x.rotation)
                        .first()
                        .copied()
                        .unwrap_or(x.position)
                };
                let mut best = refp(Point::new(0, 0));
                let mut mind = 100_000_000i64;
                if let Some(o) = self.doc.obj(x.thisobject) {
                    for el in &o.parts {
                        if let Kind::Label(l) = &el.kind {
                            if l.pin == LOCAL || l.pin == GLOBAL {
                                let m = refp(l.position);
                                let d = sq_wire_len(m, u);
                                if d < mind {
                                    mind = d;
                                    best = m;
                                }
                            }
                        }
                    }
                }
                (best, rot)
            }
            Kind::Label(l) => (l.position, rot),
            Kind::Polygon(p) => {
                let n = p.points.len();
                let first = *p.points.first()?;
                let (mut minpt, mut nxtpt) = (first, first);
                let mut mind = 100_000_000i64;
                let mut last = first;
                for w in p.points.windows(2) {
                    if let [a, b] = w {
                        let d = find_dist(*a, *b, u);
                        if d < mind {
                            mind = d;
                            minpt = *a;
                            nxtpt = *b;
                        }
                        last = *b;
                    }
                }
                if p.style & UNCLOSED == 0 && n > 0 {
                    let d = find_dist(last, first, u);
                    if d < mind {
                        minpt = last;
                        nxtpt = first;
                    }
                }
                findwirex(minpt, nxtpt, u)
            }
            _ => return None,
        })
    }

    /// `attach_to` (the "Attach" function): with at most one element selected, the
    /// element at the pointer becomes the attach-to element (or attaching is turned
    /// off again); in the normal mode a wire starts attached to it.
    // Ported from xcircuit src/events.c (attach_to)
    pub(crate) fn attach_to(&mut self, eval: &mut dyn ExprEval) -> bool {
        if self.sel.len() > 1 {
            return false;
        }
        if self.tool.attachto.is_some() {
            self.tool.attachto = None;
            self.wprintf("Unconstrained moving");
            return true;
        }
        let prev = self.sel.clone();
        let mask = (SPLINE | ARC | POLYGON | LABEL | OBJINST) as i32;
        self.select_add_element(mask, eval);
        if self.sel.len() <= prev.len() {
            self.sel = prev;
            self.wprintf("Nothing found to attach to");
            return false;
        }
        self.tool.attachto = self.sel.pop();
        self.wprintf("Constrained attach");
        if self.eventmode == crate::NORMAL_MODE {
            // start a new wire on the element
            let u = self.cursor;
            let Some((p, _)) = self.findattach(u, 0.0) else {
                self.tool.attachto = None;
                return true;
            };
            self.startwire(p);
            self.tool.attachto = None;
        }
        true
    }

    /// `select_connected_pins`: with pin attachment on, the endpoints of unselected
    /// wires on the pins of the selected instances and pin labels (`addcycle`).
    // Ported from xcircuit src/selection.c (select_connected_pins, label_connect_cycles, inst_connect_cycles)
    pub(crate) fn select_connected_pins(&mut self) {
        self.tool.pincycles.clear();
        if !self.settings.pinattach {
            return;
        }
        let Some(obj) = self.top_obj() else { return };
        let Some(o) = self.doc.obj(obj) else { return };
        let mut pins: Vec<Point> = Vec::new();
        for &i in &self.sel {
            match o.parts.get(i).map(|e| &e.kind) {
                Some(Kind::Label(l)) if l.pin == LOCAL || l.pin == GLOBAL => pins.push(l.position),
                Some(Kind::Instance(x)) => {
                    if let Some(io) = self.doc.obj(x.thisobject) {
                        for el in &io.parts {
                            if let Kind::Label(l) = &el.kind {
                                if l.pin == LOCAL || l.pin == GLOBAL {
                                    if let Some(p) = transform_points(
                                        &[l.position],
                                        x.position,
                                        x.scale,
                                        x.rotation,
                                    )
                                    .first()
                                    {
                                        pins.push(*p);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut cyc: Vec<(usize, usize)> = Vec::new();
        for (k, el) in o.parts.iter().enumerate() {
            if self.sel.contains(&k) {
                continue;
            }
            let Kind::Polygon(p) = &el.kind else { continue };
            for pin in &pins {
                // the first point on a pin; `placeselects` moves the first cycle
                if let Some(n) = p.points.iter().position(|q| q == pin) {
                    if !cyc.iter().any(|c| c.0 == k) {
                        cyc.push((k, n));
                    }
                }
            }
        }
        self.tool.pincycles = cyc;
    }

    /// `placeselects(dx, dy, userpt)`: move the dragged elements, attached to the
    /// attach-to element if there is one; wires on moved pins follow.
    // Ported from xcircuit src/events.c (placeselects)
    pub(crate) fn placeselects(&mut self, dx: i16, dy: i16, userpt: Point) {
        let attach = self
            .tool
            .attachto
            .and_then(|_| self.findattach(userpt, 0.0));
        let Some((newpos, rot)) = attach else {
            self.move_selection(dx, dy);
            self.move_pin_wires(dx, dy);
            return;
        };
        let mut rot = rot;
        while rot >= 360.0 {
            rot -= 360.0;
        }
        while rot < 0.0 {
            rot += 360.0;
        }
        let (mut ldx, mut ldy) = (dx, dy);
        for i in self.sel.clone() {
            let Some(e) = self.live_part_mut(i) else {
                continue;
            };
            let d = |a: Point| (newpos.x.wrapping_sub(a.x), newpos.y.wrapping_sub(a.y));
            match &mut e.kind {
                Kind::Instance(x) => {
                    x.position = newpos;
                    x.rotation = rot;
                }
                Kind::Label(l) => {
                    l.position = newpos;
                    l.rotation = rot;
                }
                Kind::Graphic(g) => {
                    g.position.x = g.position.x.wrapping_add(ldx);
                    g.position.y = g.position.y.wrapping_add(ldy);
                }
                Kind::Polygon(p) => {
                    let c = closepoint(&p.points, newpos);
                    if let Some(q) = p.points.get(c).copied() {
                        (ldx, ldy) = d(q);
                    }
                    crate::edit::movepoints(e, ldx, ldy);
                }
                Kind::Spline(s) => {
                    let c = if wirelength(s.ctrl[0], newpos) > wirelength(s.ctrl[3], newpos) {
                        3
                    } else {
                        0
                    };
                    (ldx, ldy) = d(s.ctrl[c]);
                    crate::edit::movepoints(e, ldx, ldy);
                }
                Kind::Arc(a) => {
                    (ldx, ldy) = d(a.position);
                    crate::edit::movepoints(e, ldx, ldy);
                }
                Kind::Path(p) => {
                    // the path point nearest the attach point (`pathclosepoint`)
                    let mut best: Option<(i32, Point)> = None;
                    for q in &p.parts {
                        let cands: Vec<Point> = match &q.kind {
                            Kind::Arc(a) => vec![a.position],
                            Kind::Polygon(pp) => pp.points.clone(),
                            Kind::Spline(s) => vec![s.ctrl[0], s.ctrl[3]],
                            _ => Vec::new(),
                        };
                        for c in cands {
                            let w = wirelength(c, newpos);
                            if best.is_none_or(|b| w < b.0) {
                                best = Some((w, c));
                            }
                        }
                    }
                    if let Some((_, c)) = best {
                        (ldx, ldy) = d(c);
                    }
                    for q in &mut p.parts {
                        crate::edit::movepoints(q, ldx, ldy);
                    }
                }
            }
        }
        self.move_pin_wires(ldx, ldy);
    }

    /// The pin-attach part of `placeselects`: move the wire points on moved pins.
    fn move_pin_wires(&mut self, dx: i16, dy: i16) {
        let manh = self.settings.manhatn;
        for (k, n) in self.tool.pincycles.clone() {
            let Some(Kind::Polygon(p)) = self.live_part_mut(k).map(|e| &mut e.kind) else {
                continue;
            };
            let Some(q) = p.points.get(n).copied() else {
                continue;
            };
            let mut np = Point::new(q.x.wrapping_add(dx), q.y.wrapping_add(dy));
            if manh {
                manhattanize(&mut np, &mut p.points, n as i32, false);
            }
            if let Some(slot) = p.points.get_mut(n) {
                *slot = np;
            }
        }
    }
}
