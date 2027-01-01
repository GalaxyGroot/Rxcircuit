// SPDX-License-Identifier: MIT
//! Element construction, point editing, move/copy/placement and rescaling.
//!
//! Ported from xcircuit src/elements.c (startwire, wire_op, trackwire, boxbutton,
//! trackbox, arcbutton, trackarc, splinebutton, trackelement, findconstrained,
//! updatepath, drawdot), src/events.c (edit, pathedit, path_op, poly_edit_op,
//! editpoints, movepoints, checkcycle, getrefpoint, getsubpart, nextpolycycle,
//! nextsplinecycle, nextarccycle, warparccycle, nextpathcycle, drag, copy_op,
//! createcopies, elementrescale, snapelement, setsnap, deletebutton), src/selection.c
//! (addcycle, addanticycle, makerefcycle, advancecycle, removecycle,
//! removeothercycles) and src/functions.c (manhattanize, UGetRescaleBox, wirelength).

use super::{
    Op, ARC_MODE, BOX_MODE, EARC_MODE, EPATH_MODE, EPOLY_MODE, ESPLINE_MODE, RESCALE_MODE,
    SPLINE_MODE, WIRE_MODE,
};
use crate::{
    Engine, Undo, ALL_TYPES, COPY_MODE, MANHATTAN, MOVE_MODE, NORMAL_MODE, RHOMBOIDA, RHOMBOIDX,
    RHOMBOIDY, TANGENTS,
};
use rxc_geom::{find_dist, RADFAC};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// Cycle flags (`pointselect.flags`).
pub const EDITX: u8 = 0x01;
pub const EDITY: u8 = 0x02;
const PROCESS: u8 = 0x08;
pub const REFERENCE: u8 = 0x10;
pub const ANTIXY: u8 = 0x20;

/// A selected point of an element being edited (`pointselect`); the C list's
/// `LASTENTRY` flag is the end of the vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cyc {
    pub number: i16,
    pub flags: u8,
}

/// Point-edit state of the element being edited: its cycles (one list per path part;
/// one list for other elements) and the edit stack (`areawin->editstack`).
#[derive(Clone, Debug, Default)]
pub(crate) struct EditData {
    pub(crate) cycles: Vec<Vec<Cyc>>,
    pub(crate) stack: Vec<Element>,
}

/// `wirelength`
// Ported from xcircuit src/functions.c (wirelength)
pub(crate) fn wirelength(a: Point, b: Point) -> i32 {
    let dx = b.x as f64 - a.x as f64;
    let dy = b.y as f64 - a.y as f64;
    (dx * dx + dy * dy).sqrt() as i32
}

fn wrap_add(p: Point, dx: i16, dy: i16) -> Point {
    Point::new(p.x.wrapping_add(dx), p.y.wrapping_add(dy))
}

// ---------------------------------------------------------------------- cycles

/// `addcycle`
// Ported from xcircuit src/selection.c (addcycle)
pub(crate) fn addcycle(cyc: &mut Vec<Cyc>, number: i16, flags: u8) {
    let f = if flags == 0 { EDITX | EDITY } else { flags };
    if let Some(c) = cyc.iter_mut().find(|c| c.number == number) {
        c.flags |= f;
    } else {
        cyc.push(Cyc { number, flags: f });
    }
}

/// `makerefcycle`
// Ported from xcircuit src/selection.c (makerefcycle)
pub(crate) fn makerefcycle(cyc: &mut [Cyc], number: i16) {
    let old = cyc
        .iter()
        .position(|c| c.flags & REFERENCE != 0)
        .or(cyc.len().checked_sub(1));
    if let Some(o) = old {
        if let Some(c) = cyc.get_mut(o) {
            c.flags &= !REFERENCE;
        }
    }
    if let Some(c) = cyc.iter_mut().find(|c| c.number == number) {
        c.flags |= REFERENCE;
    } else if let Some(c) = old.and_then(|o| cyc.get_mut(o)) {
        c.flags |= REFERENCE;
    }
}

/// The reference entry, or the first one (`checkcycle`).
fn refcycle(cyc: &[Cyc]) -> Option<&Cyc> {
    cyc.iter()
        .find(|c| c.flags & REFERENCE != 0)
        .or(cyc.first())
}

/// `checkcycle` for a point list of `points` points: the next edit point.
fn checkcycle_n(cyc: &[Cyc], points: usize, dir: i32, use_ref: bool) -> i32 {
    let c = if use_ref { refcycle(cyc) } else { cyc.first() };
    let Some(c) = c else { return -1 };
    if points == 0 {
        return -1;
    }
    let n = points as i32;
    let mut t = c.number as i32 + dir;
    if t < 0 {
        t += n;
    }
    t.rem_euclid(n)
}

/// `advancecycle`
// Ported from xcircuit src/selection.c (advancecycle)
pub(crate) fn advancecycle(cyc: &mut Vec<Cyc>, newvalue: i32) {
    if newvalue < 0 {
        cyc.clear();
        return;
    }
    if cyc.is_empty() {
        return;
    }
    // Cycles with only an X or Y flag (constrained neighbours) are removed.
    let full = EDITX | EDITY;
    let keep: Vec<Cyc> = cyc
        .iter()
        .copied()
        .filter(|c| c.flags & full == full)
        .collect();
    if keep.is_empty() {
        // The C list always keeps its first entry.
        cyc.truncate(1);
    } else {
        *cyc = keep;
    }
    if cyc.len() == 1 {
        if let Some(c) = cyc.first_mut() {
            c.number = newvalue as i16;
        }
    } else if let Some(last) = cyc.last().map(|c| c.number) {
        makerefcycle(cyc, last);
    }
}

/// `findconstrained`: in the MANHATTAN and RHOMBOID box edit modes, add the neighbours
/// of each edit point that must follow it.
// Ported from xcircuit src/elements.c (findconstrained)
pub(crate) fn findconstrained(points: &[Point], style: u16, cyc: &mut Vec<Cyc>, boxedit: i32) {
    if boxedit == 0 || cyc.is_empty() {
        return;
    }
    let n = points.len();
    for c in cyc.iter_mut() {
        c.flags |= PROCESS;
    }
    let mut i = 0usize;
    let mut guard = 0usize;
    while i < cyc.len() {
        guard += 1;
        if guard > 4 * (n + 8) * (cyc.len() + 1) {
            break;
        }
        let Some(cur) = cyc.get(i).copied() else {
            break;
        };
        if cur.flags & PROCESS == 0 {
            i += 1;
            continue;
        }
        if let Some(c) = cyc.get_mut(i) {
            c.flags &= !PROCESS;
        }
        let cycle = cur.number as i32;
        let Some(&savept) = usize::try_from(cycle).ok().and_then(|c| points.get(c)) else {
            break;
        };
        let unclosed = style & UNCLOSED != 0;
        let lcyc: i32 = if cycle == 0 {
            if unclosed {
                -1
            } else {
                n as i32 - 1
            }
        } else {
            cycle - 1
        };
        let ncyc: i32 = if cycle == n as i32 - 1 {
            if unclosed {
                -1
            } else {
                0
            }
        } else {
            cycle + 1
        };
        let lpt = usize::try_from(lcyc)
            .ok()
            .and_then(|c| points.get(c))
            .copied();
        let npt = usize::try_from(ncyc)
            .ok()
            .and_then(|c| points.get(c))
            .copied();
        if lpt == Some(savept) || npt == Some(savept) {
            for c in cyc.iter_mut() {
                c.flags &= !PROCESS;
            }
            return;
        }
        if boxedit != MANHATTAN && n <= 2 {
            for c in cyc.iter_mut() {
                c.flags &= !PROCESS;
            }
            return;
        }
        let (mut lflags, mut nflags) = (0u8, 0u8);
        if boxedit != RHOMBOIDY {
            if let Some(l) = lpt {
                if l.y == savept.y {
                    lflags |= EDITY;
                    if boxedit == RHOMBOIDX && l.x != savept.x {
                        lflags |= EDITX;
                    } else if boxedit == RHOMBOIDA {
                        if let Some(nn) = npt {
                            if nn.y != savept.y {
                                nflags |= EDITX;
                            }
                        }
                    }
                }
            }
            if let Some(nn) = npt {
                if nn.y == savept.y {
                    nflags |= EDITY;
                    if boxedit == RHOMBOIDX && nn.x != savept.x {
                        nflags |= EDITX;
                    } else if boxedit == RHOMBOIDA {
                        if let Some(l) = lpt {
                            if l.y != savept.y {
                                lflags |= EDITX;
                            }
                        }
                    }
                }
            }
        }
        if boxedit != RHOMBOIDX {
            if let Some(l) = lpt {
                if l.x == savept.x {
                    lflags |= EDITX;
                    if boxedit == RHOMBOIDY && l.y != savept.y {
                        lflags |= EDITY;
                    } else if boxedit == RHOMBOIDA {
                        if let Some(nn) = npt {
                            if nn.x != savept.x {
                                nflags |= EDITY;
                            }
                        }
                    }
                }
            }
            if let Some(nn) = npt {
                if nn.x == savept.x {
                    nflags |= EDITX;
                    if boxedit == RHOMBOIDY && nn.y != savept.y {
                        nflags |= EDITY;
                    } else if boxedit == RHOMBOIDA {
                        if let Some(l) = lpt {
                            if l.x != savept.x {
                                lflags |= EDITY;
                            }
                        }
                    }
                }
            }
        }
        let mut next = i + 1;
        if lpt.is_some() && lflags != 0 {
            addcycle(cyc, lcyc as i16, lflags);
            next = 0;
        }
        if npt.is_some() && nflags != 0 {
            addcycle(cyc, ncyc as i16, nflags);
            next = 0;
        }
        i = next;
    }
    for c in cyc.iter_mut() {
        c.flags &= !PROCESS;
    }
}

/// `manhattanize`: keep the segments next to point `cycle` (-1: the last point)
/// horizontal or vertical.
// Ported from xcircuit src/functions.c (manhattanize)
pub(crate) fn manhattanize(pos: &mut Point, pts: &mut [Point], cycle: i32, strict: bool) {
    let n = pts.len() as i32;
    if n <= 1 {
        return;
    }
    let (b, bb, f, ff): (Option<i32>, Option<i32>, Option<i32>, Option<i32>) =
        if cycle == -1 || cycle == n - 1 {
            (Some(n - 2), (n > 2).then_some(n - 3), None, None)
        } else if cycle == 0 {
            (None, None, Some(1), (n > 2).then_some(2))
        } else if cycle > 0 && cycle < n {
            (
                Some(cycle - 1),
                (cycle > 1).then_some(cycle - 2),
                Some(cycle + 1),
                (cycle < n - 2).then_some(cycle + 2),
            )
        } else {
            return;
        };
    let idx = |v: Option<i32>| v.and_then(|i| usize::try_from(i).ok());
    let mut side = |near: Option<usize>, far: Option<usize>, pos: &mut Point| {
        let Some(ni) = near else { return };
        let Some(np) = pts.get(ni).copied() else {
            return;
        };
        if let Some(fp) = far.and_then(|i| pts.get(i)).copied() {
            let mut q = np;
            if q.x == fp.x {
                q.y = pos.y;
            }
            if q.y == fp.y {
                q.x = pos.x;
            }
            if let Some(s) = pts.get_mut(ni) {
                *s = q;
            }
        } else if strict {
            let dx = (np.x as i32 - pos.x as i32).abs();
            let dy = (np.y as i32 - pos.y as i32).abs();
            if dy > dx {
                pos.x = np.x;
            } else {
                pos.y = np.y;
            }
        }
    };
    side(idx(b), idx(bb), pos);
    side(idx(f), idx(ff), pos);
}

/// `movepoints`: move a whole element.
// Ported from xcircuit src/events.c (movepoints)
pub(crate) fn movepoints(e: &mut Element, dx: i16, dy: i16) {
    match &mut e.kind {
        Kind::Instance(i) => i.position = wrap_add(i.position, dx, dy),
        Kind::Graphic(g) => g.position = wrap_add(g.position, dx, dy),
        Kind::Label(l) => l.position = wrap_add(l.position, dx, dy),
        Kind::Path(p) => {
            for q in &mut p.parts {
                crate::edit::movepoints(q, dx, dy);
            }
        }
        _ => crate::edit::movepoints(e, dx, dy),
    }
}

/// `editpoints`: move the edit points of an element (all of it if it has none).
// Ported from xcircuit src/events.c (editpoints)
pub(crate) fn editpoints(e: &mut Element, cycles: &[Vec<Cyc>], dx: i16, dy: i16) {
    let first: &[Cyc] = cycles.first().map(|v| v.as_slice()).unwrap_or(&[]);
    match &mut e.kind {
        Kind::Polygon(p) => {
            if first.is_empty() {
                for q in &mut p.points {
                    *q = wrap_add(*q, dx, dy);
                }
            } else {
                for c in first {
                    if let Some(q) = usize::try_from(c.number)
                        .ok()
                        .and_then(|n| p.points.get_mut(n))
                    {
                        if c.flags & EDITX != 0 {
                            q.x = q.x.wrapping_add(dx);
                        }
                        if c.flags & EDITY != 0 {
                            q.y = q.y.wrapping_add(dy);
                        }
                    }
                }
            }
        }
        Kind::Spline(s) => {
            if first.is_empty() {
                for q in &mut s.ctrl {
                    *q = wrap_add(*q, dx, dy);
                }
            } else {
                for c in first {
                    let cycle = c.number;
                    if !(0..4).contains(&cycle) {
                        continue;
                    }
                    if cycle == 0 || cycle == 3 {
                        let cp = if cycle == 0 { 1 } else { 2 };
                        if let Some(q) = s.ctrl.get_mut(cp) {
                            if c.flags & EDITX != 0 {
                                q.x = q.x.wrapping_add(dx);
                            }
                            if c.flags & EDITY != 0 {
                                q.y = q.y.wrapping_add(dy);
                            }
                        }
                    }
                    if let Some(q) = s.ctrl.get_mut(cycle as usize) {
                        if c.flags & EDITX != 0 {
                            q.x = q.x.wrapping_add(dx);
                        }
                        if c.flags & EDITY != 0 {
                            q.y = q.y.wrapping_add(dy);
                        }
                        if c.flags & ANTIXY != 0 {
                            q.x = q.x.wrapping_sub(dx);
                            q.y = q.y.wrapping_sub(dy);
                        }
                    }
                }
            }
            s.calc();
        }
        Kind::Path(path) => {
            let any = cycles.iter().any(|c| !c.is_empty());
            for (k, q) in path.parts.iter_mut().enumerate() {
                if !any {
                    crate::edit::movepoints(q, dx, dy);
                } else if let Some(c) = cycles.get(k).filter(|c| !c.is_empty()) {
                    editpoints(q, std::slice::from_ref(c), dx, dy);
                }
            }
        }
        _ => movepoints(e, dx, dy),
    }
}

/// The point of the reference cycle of point list `cyc`.
fn cycle_point(e: &Element, cyc: &[Cyc]) -> Option<Point> {
    let c = cyc.iter().find(|c| c.flags & REFERENCE != 0)?;
    let n = usize::try_from(c.number).ok()?;
    match &e.kind {
        Kind::Polygon(p) => p.points.get(n).copied(),
        Kind::Spline(s) => s.ctrl.get(n).copied(),
        _ => None,
    }
}

/// `getsubpart`: the path part holding the reference cycle.
fn getsubpart(cycles: &[Vec<Cyc>]) -> Option<usize> {
    cycles
        .iter()
        .position(|c| c.iter().any(|x| x.flags & REFERENCE != 0))
}

/// `warparccycle`: the position of edit point `cycle` of an arc.
// Ported from xcircuit src/events.c (warparccycle)
pub(crate) fn warparccycle(a: &Arc, cycle: i16) -> Point {
    let r = (a.radius as i32).abs() as f64;
    let at = |ang: f32| {
        let rad = ang as f64 * RADFAC;
        Point::new(
            (a.position.x as f64 + r * rad.cos()) as i16,
            (a.position.y as f64 + a.yaxis as f64 * rad.sin()) as i16,
        )
    };
    match cycle {
        1 => at(a.angle1),
        2 => at(a.angle2),
        3 => Point::new(a.position.x, a.position.y.wrapping_add(a.yaxis)),
        _ => Point::new((a.position.x as i32 + r as i32) as i16, a.position.y),
    }
}

/// `updatepath`: make the joined ends of neighbouring path parts follow edit points.
// Ported from xcircuit src/elements.c (updatepath)
fn updatepath(path: &Path, cycles: &mut Vec<Vec<Cyc>>, boxedit: i32) {
    let np = path.parts.len();
    cycles.resize(np, Vec::new());
    for (k, part) in path.parts.iter().enumerate() {
        if let (Kind::Polygon(p), Some(c)) = (&part.kind, cycles.get_mut(k)) {
            findconstrained(&p.points, p.style, c, boxedit);
        }
    }
    if np == 0 {
        return;
    }
    let lastpt = |part: &Element| -> Option<i16> {
        match &part.kind {
            Kind::Polygon(p) => Some(p.points.len() as i16 - 1),
            Kind::Spline(_) => Some(3),
            _ => None,
        }
    };
    let unclosed = path.style & UNCLOSED != 0;
    let locparts = if unclosed { np - 1 } else { np };
    for g in 0..locparts {
        let ng = if g == np - 1 { 0 } else { g + 1 };
        let Some(part) = path.parts.get(g) else {
            continue;
        };
        let Some(cycle) = lastpt(part) else { continue };
        let Some(f) = cycles
            .get(g)
            .and_then(|c| c.iter().find(|x| x.number == cycle))
            .map(|x| x.flags & (EDITX | EDITY))
        else {
            continue;
        };
        if let Some(c) = cycles.get_mut(ng) {
            addcycle(c, 0, f);
        }
        if let (Some(Kind::Polygon(p)), Some(c)) =
            (path.parts.get(ng).map(|e| &e.kind), cycles.get_mut(ng))
        {
            findconstrained(&p.points, p.style, c, boxedit);
        }
    }
    let lo = if unclosed { 1 } else { 0 };
    for g in (lo..np).rev() {
        let ng = if g == 0 { np - 1 } else { g - 1 };
        let Some(f) = cycles
            .get(g)
            .and_then(|c| c.iter().find(|x| x.number == 0))
            .map(|x| x.flags & (EDITX | EDITY))
        else {
            continue;
        };
        let Some(nl) = path.parts.get(ng).and_then(lastpt) else {
            continue;
        };
        if let Some(c) = cycles.get_mut(ng) {
            addcycle(c, nl, f);
        }
    }
}

/// `addanticycle`: with the TANGENTS path edit style, the control point of the
/// neighbouring spline mirrors the one being edited.
// Ported from xcircuit src/selection.c (addanticycle)
fn addanticycle(path: &Path, cycles: &mut [Vec<Cyc>], k: usize, cycle: i32, pathedit: i32) {
    if pathedit != TANGENTS {
        return;
    }
    let np = path.parts.len();
    let is_spline = |i: usize| matches!(path.parts.get(i).map(|e| &e.kind), Some(Kind::Spline(_)));
    let ctrl = |i: usize, c: usize| match path.parts.get(i).map(|e| &e.kind) {
        Some(Kind::Spline(s)) => s.ctrl.get(c).copied(),
        _ => None,
    };
    let closed = path.style & UNCLOSED == 0;
    if cycle == 1 {
        if k > 0 {
            if is_spline(k - 1) {
                if let Some(c) = cycles.get_mut(k - 1) {
                    addcycle(c, 2, ANTIXY);
                }
            }
        } else if closed && np > 0 {
            let r = np - 1;
            if is_spline(r) && ctrl(k, 0) == ctrl(r, 3) {
                if let Some(c) = cycles.get_mut(r) {
                    addcycle(c, 2, ANTIXY);
                }
            }
        }
    } else if cycle == 2 {
        if k + 1 < np {
            if is_spline(k + 1) {
                if let Some(c) = cycles.get_mut(k + 1) {
                    addcycle(c, 1, ANTIXY);
                }
            }
        } else if closed && is_spline(0) && ctrl(k, 3) == ctrl(0, 0) {
            if let Some(c) = cycles.get_mut(0) {
                addcycle(c, 1, ANTIXY);
            }
        }
    }
}

/// `nextpathcycle`: the next edit point of a path, moving on to the next part at the
/// end of one. Returns the point to warp to.
// Ported from xcircuit src/events.c (nextpathcycle)
fn nextpathcycle(
    path: &Path,
    cycles: &mut Vec<Vec<Cyc>>,
    dir: i32,
    boxedit: i32,
    pathedit: i32,
) -> Option<Point> {
    let np = path.parts.len();
    cycles.resize(np, Vec::new());
    let pi = getsubpart(cycles)?;
    let part = path.parts.get(pi)?;
    let curpt;
    match &part.kind {
        Kind::Polygon(p) => {
            let cyc = cycles.get_mut(pi)?;
            let first = *cyc.first()?;
            curpt = *p.points.get(usize::try_from(first.number).ok()?)?;
            let nc = checkcycle_n(cyc, p.points.len(), dir, true);
            advancecycle(cyc, nc);
            let num = cyc.first()?.number as usize;
            if num < p.points.len() && num > 0 {
                let w = p.points.get(num).copied();
                for (k, c) in cycles.iter_mut().enumerate() {
                    if k != pi {
                        c.clear();
                    }
                }
                updatepath(path, cycles, boxedit);
                return w;
            }
        }
        Kind::Spline(s) => {
            let cyc = cycles.get_mut(pi)?;
            let first = *cyc.first()?;
            curpt = *s.ctrl.get(usize::try_from(first.number).ok()?)?;
            let nc = checkcycle_n(cyc, 4, dir, true);
            advancecycle(cyc, nc);
            let num = cyc.first()?.number as usize;
            if num < 4 && num > 0 {
                let w = s.ctrl.get(num).copied();
                for (k, c) in cycles.iter_mut().enumerate() {
                    if k != pi {
                        c.clear();
                    }
                }
                updatepath(path, cycles, boxedit);
                if nc == 1 || nc == 2 {
                    addanticycle(path, cycles, pi, nc, pathedit);
                }
                return w;
            }
        }
        _ => return None,
    }
    let ng = if dir > 0 {
        if pi + 1 >= np {
            0
        } else {
            pi + 1
        }
    } else if pi == 0 {
        np - 1
    } else {
        pi - 1
    };
    for c in cycles.iter_mut() {
        c.clear();
    }
    let mut warp = None;
    match path.parts.get(ng).map(|e| &e.kind) {
        Some(Kind::Polygon(p)) => {
            let n = p.points.len();
            let mut cycle = if dir > 0 { 0 } else { n as i32 - 1 };
            if let Some(c) = cycles.get_mut(ng) {
                addcycle(c, cycle as i16, 0);
                makerefcycle(c, cycle as i16);
                if usize::try_from(cycle).ok().and_then(|i| p.points.get(i)) == Some(&curpt) {
                    let nc = checkcycle_n(c, n, 1, true);
                    advancecycle(c, nc);
                    cycle = nc;
                }
            }
            warp = usize::try_from(cycle)
                .ok()
                .and_then(|i| p.points.get(i))
                .copied();
        }
        Some(Kind::Spline(s)) => {
            let mut cycle: i32 = if dir > 0 { 0 } else { 3 };
            let mut anti = false;
            if let Some(c) = cycles.get_mut(ng) {
                addcycle(c, cycle as i16, 0);
                makerefcycle(c, cycle as i16);
                if s.ctrl.get(cycle as usize) == Some(&curpt) {
                    let nc = checkcycle_n(c, 4, 1, true);
                    advancecycle(c, nc);
                    cycle = nc;
                    anti = cycle == 1 || cycle == 2;
                }
            }
            if anti {
                addanticycle(path, cycles, ng, cycle, pathedit);
            }
            warp = usize::try_from(cycle)
                .ok()
                .and_then(|i| s.ctrl.get(i))
                .copied();
        }
        _ => {}
    }
    updatepath(path, cycles, boxedit);
    warp
}

/// Whether a spline's control points all coincide (a zero-length spline).
fn spline_degenerate(s: &Spline) -> bool {
    s.ctrl.iter().all(|c| *c == s.ctrl[0])
}

// ---------------------------------------------------------------------- engine

impl Engine {
    /// Append a new element to the current object as the element under construction
    /// and select it.
    fn begin_new(&mut self, label: &'static str, e: Element) -> bool {
        self.unselect_all();
        if !self.live_begin(label) {
            return false;
        }
        let Some(obj) = self.tool.live.as_ref().map(|l| l.obj) else {
            return false;
        };
        let (_, idx) = self.push_part(obj, e);
        self.sel = vec![idx];
        true
    }

    /// `startwire`: start a polygon (wire) at `p` (already snapped).
    // Ported from xcircuit src/elements.c (startwire)
    pub(crate) fn startwire(&mut self, p: Point) -> bool {
        let style = UNCLOSED | (self.settings.style & (DASHED | DOTTED));
        let e = Element::new(
            self.settings.color,
            Kind::Polygon(Polygon {
                style,
                width: self.settings.linewidth,
                points: vec![p, p],
            }),
        );
        if !self.begin_new("Wire", e) {
            return false;
        }
        self.save = p;
        self.eventmode = WIRE_MODE;
        true
    }

    /// `trackwire`
    // Ported from xcircuit src/elements.c (trackwire)
    pub(crate) fn trackwire(&mut self, p: Point) {
        let attached = self.tool.attachto.and_then(|_| self.findattach(p, 0.0));
        let mut newpos = attached.map(|a| a.0).unwrap_or_else(|| self.snap(p));
        let manh = self.settings.manhatn && attached.is_none();
        let save = self.save;
        let Some(i) = self.editpart() else { return };
        let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &mut e.kind) else {
            return;
        };
        if manh && w.points.len() == 2 {
            manhattanize(&mut newpos, &mut w.points, -1, true);
        }
        if save != newpos {
            if manh && w.points.len() > 2 {
                manhattanize(&mut newpos, &mut w.points, -1, true);
            }
            if let Some(last) = w.points.last_mut() {
                *last = newpos;
            }
            self.save = newpos;
        }
    }

    /// `wire_op`: a click, finish or cancel while a wire is drawn.
    // Ported from xcircuit src/elements.c (wire_op)
    pub(crate) fn wire_op(&mut self, op: Op, p: Point, eval: &mut dyn ExprEval) {
        let mut userpt = self.snap(p);
        let attached = self
            .tool
            .attachto
            .and_then(|_| self.findattach(userpt, 0.0));
        if let Some((a, _)) = attached {
            userpt = a;
            self.tool.attachto = None;
        }
        let manh = self.settings.manhatn && attached.is_none();
        let style = self.settings.style;
        let Some(i) = self.editpart() else { return };
        let (n, prev) = {
            let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &mut e.kind) else {
                return;
            };
            if manh {
                manhattanize(&mut userpt, &mut w.points, -1, true);
            }
            if let Some(last) = w.points.last_mut() {
                *last = userpt;
            }
            let n = w.points.len();
            (n, w.points.get(n.wrapping_sub(2)).copied())
        };
        if op == Op::Cancel {
            self.live_cancel();
            self.sel.clear();
            self.eventmode = NORMAL_MODE;
            return;
        }
        let mut alive = true;
        if op == Op::CancelLast || prev == Some(userpt) {
            if n <= 2 {
                self.live_cancel();
                self.sel.clear();
                self.eventmode = NORMAL_MODE;
                alive = false;
            } else if let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &mut e.kind) {
                w.points.pop();
                if w.points.len() == 2 {
                    w.style = UNCLOSED | (style & (DASHED | DOTTED));
                }
            }
        }
        if alive && (op == Op::Start || op == Op::Continue) {
            if let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &mut e.kind) {
                if w.points.len() == 2 {
                    w.style = style;
                }
                if w.points.len() < u16::MAX as usize {
                    w.points.push(userpt);
                }
            }
        }
        if alive && op == Op::FinishElement {
            if let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &mut e.kind) {
                while w.points.len() > 2 {
                    let l = w.points.len();
                    if w.points.get(l - 1) != w.points.get(l - 2) {
                        break;
                    }
                    w.points.pop();
                }
            }
            self.live_commit(&[], eval);
        }
        if alive && op == Op::CancelLast {
            if let Some(Kind::Polygon(w)) = self.live_part_mut(i).map(|e| &e.kind) {
                self.tool.warp = w.points.last().copied();
            }
        }
        if op == Op::FinishElement {
            self.eventmode = NORMAL_MODE;
        }
    }

    /// `boxbutton`
    // Ported from xcircuit src/elements.c (boxbutton, polydefaults)
    pub(crate) fn boxbutton(&mut self, p: Point) -> bool {
        let u = self.snap(p);
        let e = Element::new(
            self.settings.color,
            Kind::Polygon(Polygon {
                style: self.settings.style & !UNCLOSED,
                width: self.settings.linewidth,
                points: vec![u; 4],
            }),
        );
        if !self.begin_new("Box", e) {
            return false;
        }
        self.save = u;
        self.eventmode = BOX_MODE;
        true
    }

    /// `trackbox`
    // Ported from xcircuit src/elements.c (trackbox)
    pub(crate) fn trackbox(&mut self, p: Point) {
        let newpos = self.snap(p);
        if self.save == newpos {
            return;
        }
        let Some(i) = self.editpart() else { return };
        if let Some(Kind::Polygon(b)) = self.live_part_mut(i).map(|e| &mut e.kind) {
            if let Some(q) = b.points.get_mut(1) {
                q.y = newpos.y;
            }
            if let Some(q) = b.points.get_mut(2) {
                *q = newpos;
            }
            if let Some(q) = b.points.get_mut(3) {
                q.x = newpos.x;
            }
        }
        self.save = newpos;
    }

    /// `arcbutton`
    // Ported from xcircuit src/elements.c (arcbutton, arcdefaults)
    pub(crate) fn arcbutton(&mut self, p: Point) -> bool {
        let u = self.snap(p);
        let mut a = Arc {
            style: self.settings.style,
            width: self.settings.linewidth,
            radius: 0,
            yaxis: 0,
            angle1: 0.0,
            angle2: 360.0,
            position: u,
            points: Vec::new(),
        };
        a.calc();
        if !self.begin_new("Arc", Element::new(self.settings.color, Kind::Arc(a))) {
            return false;
        }
        self.tool.saveratio = 1.0;
        self.tool.edit = Some(EditData {
            cycles: vec![vec![Cyc {
                number: 0,
                flags: EDITX | EDITY,
            }]],
            stack: Vec::new(),
        });
        self.save = u;
        self.eventmode = ARC_MODE;
        true
    }

    /// `trackarc`
    // Ported from xcircuit src/elements.c (trackarc)
    pub(crate) fn trackarc(&mut self, p: Point) {
        let newpos = self.snap(p);
        if self.save == newpos {
            return;
        }
        let cycle = self
            .tool
            .edit
            .as_ref()
            .and_then(|d| d.cycles.first())
            .and_then(|c| c.first())
            .map(|c| c.number)
            .unwrap_or(-1);
        let mut saveratio = self.tool.saveratio;
        let Some(i) = self.editpart() else { return };
        let Some(Kind::Arc(a)) = self.live_part_mut(i).map(|e| &mut e.kind) else {
            return;
        };
        if cycle == 1 || cycle == 2 {
            let adjrat = if a.yaxis == 0 {
                1.0
            } else {
                (a.radius as i32).abs() as f64 / a.yaxis as f64
            };
            let mut tmpang = (((newpos.y as f64 - a.position.y as f64) * adjrat)
                .atan2(newpos.x as f64 - a.position.x as f64)
                / RADFAC) as f32;
            if cycle == 1 {
                if tmpang > a.angle2 {
                    tmpang -= 360.0;
                } else if a.angle2 - tmpang > 360.0 {
                    a.angle2 -= 360.0;
                }
                a.angle1 = tmpang;
            } else {
                if tmpang < a.angle1 {
                    tmpang += 360.0;
                } else if tmpang - a.angle1 > 360.0 {
                    a.angle1 += 360.0;
                }
                a.angle2 = tmpang;
            }
            if a.angle2 <= 0.0 {
                a.angle2 += 360.0;
                a.angle1 += 360.0;
            }
            if a.angle2 <= a.angle1 {
                a.angle1 -= 360.0;
            }
        } else if cycle == 0 {
            let direc = a.radius < 0;
            a.radius = wirelength(newpos, a.position) as i16;
            let y = a.radius as f64 * saveratio;
            a.yaxis = if y.is_finite() { y as i16 } else { a.radius };
            if direc {
                a.radius = a.radius.wrapping_neg();
            }
        } else {
            a.yaxis = wirelength(newpos, a.position) as i16;
            if a.radius != 0 {
                saveratio = a.yaxis as f64 / a.radius as f64;
            }
        }
        a.calc();
        self.tool.saveratio = saveratio;
        self.save = newpos;
    }

    /// `splinebutton`
    // Ported from xcircuit src/elements.c (splinebutton, splinedefaults)
    pub(crate) fn splinebutton(&mut self, p: Point) -> bool {
        let u = self.snap(p);
        let half = self
            .doc
            .pages
            .get(self.doc.page)
            .map(|pg| pg.gridspace / 2.0)
            .filter(|v| v.is_finite())
            .unwrap_or(16.0) as i32;
        let mut ctrl = [u; 4];
        ctrl[1].x = (ctrl[1].x as i32 + half) as i16;
        ctrl[2].x = (ctrl[2].x as i32 - half) as i16;
        let e = self.new_spline(ctrl);
        if !self.begin_new("Spline", e) {
            return false;
        }
        self.tool.edit = Some(EditData {
            cycles: vec![vec![Cyc {
                number: 3,
                flags: EDITX | EDITY | REFERENCE,
            }]],
            stack: Vec::new(),
        });
        self.save = u;
        self.eventmode = SPLINE_MODE;
        true
    }

    /// The reference point of the element being edited (`getrefpoint`, with the
    /// defaults of `trackelement`).
    pub(crate) fn edit_refpoint(&self) -> Option<Point> {
        let e = self.part_ref(self.editpart()?)?;
        let cycles: &[Vec<Cyc>] = self
            .tool
            .edit
            .as_ref()
            .map(|d| d.cycles.as_slice())
            .unwrap_or(&[]);
        let first: &[Cyc] = cycles.first().map(|v| v.as_slice()).unwrap_or(&[]);
        match &e.kind {
            Kind::Polygon(p) => cycle_point(e, first).or(p.points.first().copied()),
            Kind::Spline(s) => cycle_point(e, first).or(Some(s.ctrl[0])),
            Kind::Arc(a) => Some(a.position),
            Kind::Instance(i) => Some(i.position),
            Kind::Graphic(g) => Some(g.position),
            Kind::Path(path) => {
                let k = getsubpart(cycles)?;
                cycle_point(path.parts.get(k)?, cycles.get(k)?)
            }
            Kind::Label(_) => None,
        }
    }

    /// `trackelement`: move the edit points with the pointer.
    // Ported from xcircuit src/elements.c (trackelement)
    pub(crate) fn trackelement(&mut self, p: Point) {
        let mut newpos = self.snap(p);
        // force attachment if required
        if let Some((a, _)) = self
            .tool
            .attachto
            .and_then(|_| self.findattach(newpos, 0.0))
        {
            newpos = a;
        }
        if self.save == newpos {
            return;
        }
        let Some(r) = self.edit_refpoint() else {
            return;
        };
        let dx = newpos.x.wrapping_sub(r.x);
        let dy = newpos.y.wrapping_sub(r.y);
        let cycles = self
            .tool
            .edit
            .as_ref()
            .map(|d| d.cycles.clone())
            .unwrap_or_default();
        let others = self.tool.edit_others.clone();
        for (k, i) in self.sel.clone().into_iter().enumerate() {
            let other: &[Vec<Cyc>] = others.get(&i).map(|v| v.as_slice()).unwrap_or(&[]);
            if let Some(e) = self.live_part_mut(i) {
                if k == 0 {
                    editpoints(e, &cycles, dx, dy);
                } else {
                    editpoints(e, other, dx, dy);
                }
            }
        }
        self.save = newpos;
    }

    /// The element being edited, its edit data and the edit settings, together.
    fn with_edit<R>(
        &mut self,
        f: impl FnOnce(&mut Element, &mut EditData, i32, i32) -> R,
    ) -> Option<R> {
        let i = self.editpart()?;
        let obj = self.tool.live.as_ref()?.obj;
        let (boxedit, pathedit) = (self.settings.boxedit, self.settings.pathedit);
        let Engine { doc, tool, .. } = self;
        let e = doc.obj_mut(obj)?.parts.get_mut(i)?;
        let d = tool.edit.get_or_insert_with(EditData::default);
        Some(f(e, d, boxedit, pathedit))
    }

    /// Push the current state of the edited element on the edit stack.
    fn editpush(&mut self) {
        let _ = self.with_edit(|e, d, _, _| {
            if d.stack.len() < 4096 {
                d.stack.push(e.clone());
            }
        });
    }

    /// The "next point" step of the current edit mode (`nextpolycycle`,
    /// `nextsplinecycle`, `nextarccycle`, `nextpathcycle`).
    fn nextcycle(&mut self, dir: i32) {
        let mut msg = None;
        let warp = self
            .with_edit(|e, d, boxedit, pathedit| {
                if d.cycles.is_empty() {
                    d.cycles.push(Vec::new());
                }
                match &mut e.kind {
                    Kind::Polygon(p) => {
                        let c = d.cycles.first_mut()?;
                        let nc = checkcycle_n(c, p.points.len(), dir, true);
                        advancecycle(c, nc);
                        findconstrained(&p.points, p.style, c, boxedit);
                        let n = c.first()?.number;
                        p.points.get(usize::try_from(n).ok()?).copied()
                    }
                    Kind::Spline(s) => {
                        let c = d.cycles.first_mut()?;
                        let nc = checkcycle_n(c, 4, dir, true);
                        advancecycle(c, nc);
                        msg = Some(if nc == 1 || nc == 2 {
                            "Adjust control point"
                        } else {
                            "Adjust endpoint position"
                        });
                        s.ctrl.get(usize::try_from(nc).ok()?).copied()
                    }
                    Kind::Arc(a) => {
                        let c = d.cycles.first_mut()?;
                        let nc = checkcycle_n(c, 4, dir, false);
                        advancecycle(c, nc);
                        msg = Some(match nc {
                            0 => "Adjust arc radius",
                            3 => "Adjust ellipse minor axis",
                            _ => "Adjust arc endpoint",
                        });
                        Some(warparccycle(a, nc as i16))
                    }
                    Kind::Path(path) => nextpathcycle(path, &mut d.cycles, dir, boxedit, pathedit),
                    _ => None,
                }
            })
            .flatten();
        if let Some(m) = msg {
            self.wprintf(m);
        }
        if let Some(w) = warp {
            self.tool.warp = Some(w);
            if self.eventmode == ARC_MODE || self.eventmode == EARC_MODE {
                self.save = w;
            }
        }
    }

    /// End a point-edit or construction mode, keeping (committing) the element.
    fn end_edit(&mut self, remove: bool, eval: &mut dyn ExprEval) {
        let r: Vec<usize> = if remove {
            self.editpart().into_iter().collect()
        } else {
            Vec::new()
        };
        self.live_commit(&r, eval);
        self.eventmode = NORMAL_MODE;
    }

    /// Restore the edited element from the edit stack (`Cancel Last`): None if the
    /// stack was empty, else whether it still has entries (editing continues).
    fn edit_pop(&mut self) -> Option<bool> {
        self.with_edit(|e, d, _, _| {
            let top = d.stack.pop()?;
            *e = top;
            Some(!d.stack.is_empty())
        })
        .flatten()
    }

    /// The end of a `Cancel Last`: continue with the previous edit point, keep the
    /// element, or (nothing to go back to while creating it) drop it.
    fn cancel_last(&mut self, dir: i32, creating: bool, eval: &mut dyn ExprEval) {
        match self.edit_pop() {
            Some(true) => self.nextcycle(dir),
            Some(false) => self.end_edit(false, eval),
            None => {
                if creating {
                    self.live_cancel();
                    self.sel.clear();
                    self.eventmode = NORMAL_MODE;
                } else {
                    self.end_edit(false, eval);
                }
            }
        }
    }

    /// `path_op`: continue, finish or cancel in the construction and point edit modes.
    // Ported from xcircuit src/events.c (path_op)
    pub(crate) fn path_op(&mut self, op: Op, eval: &mut dyn ExprEval) {
        self.tool.attachto = None;
        let mut op = op;
        if op == Op::Continue && self.sel.len() > 1 {
            op = Op::FinishElement;
        }
        let mode = self.eventmode;
        let Some(e) = self.editpart().and_then(|i| self.part_ref(i)).cloned() else {
            self.live_cancel();
            self.eventmode = NORMAL_MODE;
            return;
        };
        let creating = matches!(mode, ARC_MODE | SPLINE_MODE | BOX_MODE);
        // Escape cancels the whole operation (see the module notes).
        if op == Op::Cancel {
            self.live_cancel();
            self.sel.clear();
            self.eventmode = NORMAL_MODE;
            return;
        }
        let finishing = op == Op::FinishElement || op == Op::Finish;
        match &e.kind {
            Kind::Polygon(b) if mode == BOX_MODE => {
                let ok = match (
                    b.points.first(),
                    b.points.get(1),
                    b.points.get(2),
                    b.points.get(3),
                ) {
                    (Some(p0), Some(p1), Some(p2), Some(p3)) => p0.x != p2.x && p1.y != p3.y,
                    _ => false,
                };
                if ok {
                    self.live_commit(&[], eval);
                } else {
                    self.live_cancel();
                }
                self.sel.clear();
                self.eventmode = NORMAL_MODE;
            }
            Kind::Polygon(p) => {
                if op == Op::Continue {
                    self.nextcycle(1);
                    self.editpush();
                } else if finishing {
                    let degenerate = p.points.windows(2).all(|w| w.first() == w.get(1));
                    self.end_edit(degenerate, eval);
                } else {
                    self.cancel_last(-1, false, eval);
                }
            }
            Kind::Path(_) => {
                if op == Op::Continue {
                    self.nextcycle(1);
                    self.editpush();
                } else if finishing {
                    self.end_edit(false, eval);
                } else {
                    self.cancel_last(1, false, eval);
                }
            }
            Kind::Arc(a) => {
                if op == Op::Continue {
                    self.nextcycle(1);
                    self.editpush();
                } else if finishing {
                    if a.radius != 0 && a.yaxis != 0 && a.angle1 != a.angle2 {
                        self.end_edit(false, eval);
                    } else if creating {
                        self.live_cancel();
                        self.sel.clear();
                        self.eventmode = NORMAL_MODE;
                    } else {
                        self.end_edit(true, eval);
                    }
                } else {
                    self.cancel_last(-1, creating, eval);
                }
            }
            Kind::Spline(s) => {
                if op == Op::Continue {
                    self.nextcycle(-1);
                    self.editpush();
                } else if !spline_degenerate(s) {
                    if finishing {
                        self.end_edit(false, eval);
                    } else {
                        self.cancel_last(1, creating, eval);
                    }
                } else if creating {
                    self.live_cancel();
                    self.sel.clear();
                    self.eventmode = NORMAL_MODE;
                } else {
                    self.end_edit(true, eval);
                }
            }
            _ => {
                self.live_cancel();
                self.eventmode = NORMAL_MODE;
            }
        }
    }

    /// `poly_edit_op(XCF_Edit_Param)` ("Parameterize Point"): make the x and y of the
    /// edited point of a polygon parameters of the current object
    /// (`makenumericalp(P_POSITION_X/Y)`), with the point's coordinates as defaults.
    // Ported from xcircuit src/events.c (poly_edit_op) and src/parameter.c (makenumericalp, getnumericalpkey)
    pub(crate) fn parameterize_point(&mut self) -> bool {
        let Some(obj) = self.tool.live.as_ref().map(|l| l.obj) else {
            return false;
        };
        let found = self
            .with_edit(|e, d, _, _| {
                let k = match &e.kind {
                    Kind::Path(_) => getsubpart(&d.cycles)?,
                    _ => 0,
                };
                let cyc = d.cycles.get(k)?;
                let poly = match &e.kind {
                    Kind::Polygon(p) => p,
                    Kind::Path(path) => match path.parts.get(k).map(|x| &x.kind) {
                        Some(Kind::Polygon(p)) => p,
                        _ => return None,
                    },
                    _ => return None,
                };
                let cycle = usize::try_from(checkcycle_n(cyc, poly.points.len(), 0, true)).ok()?;
                let pt = *poly.points.get(cycle)?;
                let passed = match &e.kind {
                    Kind::Path(path) => path
                        .parts
                        .get(k)
                        .map(|x| x.passed.clone())
                        .unwrap_or_default(),
                    _ => e.passed.clone(),
                };
                Some((k, cycle, pt, passed))
            })
            .flatten();
        let Some((k, cycle, pt, passed)) = found else {
            return false;
        };
        let mut made = false;
        for (mode, value) in [(P_POSITION_X, pt.x), (P_POSITION_Y, pt.y)] {
            let params = self
                .doc
                .obj(obj)
                .map(|o| o.params.clone())
                .unwrap_or_default();
            // no two parameters of the same kind on one point
            let dup = passed.iter().any(|ep| {
                params.iter().any(|op| op.key == ep.key && op.which == mode)
                    && ep.pointno() == cycle as i32
            });
            if dup {
                self.fprintf("Cannot duplicate a point parameter!\n");
                continue;
            }
            let base = if mode == P_POSITION_X {
                "p_xps"
            } else {
                "p_yps"
            };
            let mut key = base.to_string();
            let mut pidx = 0;
            while params.iter().any(|p| p.key == key) && pidx < 100_000 {
                pidx += 1;
                key = format!("{base}{pidx}");
            }
            if let Some(o) = self.doc.obj_mut(obj) {
                o.params.insert(
                    0,
                    OParam {
                        key: key.clone(),
                        which: mode,
                        value: ParamValue::Int(value as i32),
                    },
                );
            }
            self.incr_changes(obj);
            let ep = EParam {
                key,
                flags: 0,
                pdata: EParamData::Point(cycle as i32),
            };
            self.with_edit(|e, _, _, _| {
                let target = match &mut e.kind {
                    Kind::Path(path) => path.parts.get_mut(k),
                    _ => Some(e),
                };
                if let Some(t) = target {
                    t.passed.insert(0, ep);
                }
            });
            made = true;
        }
        made
    }

    /// `poly_edit_op`: delete, insert or append a point of the edited polygon.
    // Ported from xcircuit src/events.c (poly_edit_op)
    pub(crate) fn poly_edit_op(&mut self, name: &str) -> bool {
        let del = name == "Delete Point";
        let append = name == "Append Point";
        let done = self
            .with_edit(|e, d, _, _| {
                if d.cycles.is_empty() {
                    d.cycles.push(Vec::new());
                }
                let (poly, ci) = match &mut e.kind {
                    Kind::Polygon(p) => (p, 0usize),
                    Kind::Path(path) => {
                        let k = getsubpart(&d.cycles)?;
                        match path.parts.get_mut(k).map(|x| &mut x.kind) {
                            Some(Kind::Polygon(p)) => (p, k),
                            _ => return None,
                        }
                    }
                    _ => return None,
                };
                let cyc = d.cycles.get(ci)?;
                let cycle = usize::try_from(checkcycle_n(cyc, poly.points.len(), 0, true)).ok()?;
                if del {
                    if poly.points.len() < 3 {
                        return Some(false);
                    }
                    if poly.points.len() == 3 && poly.style & UNCLOSED == 0 {
                        poly.style |= UNCLOSED;
                    }
                    if cycle < poly.points.len() {
                        poly.points.remove(cycle);
                    }
                } else {
                    if poly.points.len() >= u16::MAX as usize {
                        return Some(false);
                    }
                    let q = *poly.points.get(cycle)?;
                    poly.points.insert(cycle, q);
                }
                Some(true)
            })
            .flatten();
        match done {
            Some(true) => {
                if del {
                    self.nextcycle(-1);
                } else if append {
                    self.nextcycle(1);
                }
                true
            }
            _ => false,
        }
    }

    /// `edit`: edit the selected element (or the one at the pointer): point editing for
    /// polygons, arcs, splines and paths, text editing for labels.
    // Ported from xcircuit src/events.c (edit, pathedit)
    pub(crate) fn edit(&mut self, p: Point, eval: &mut dyn ExprEval) -> bool {
        if self.sel.is_empty() {
            self.select_element(ALL_TYPES as i32, eval);
        } else if !self.hierstack.is_empty() {
            self.unselect_all();
            self.select_element(ALL_TYPES as i32, eval);
        }
        if self.sel.is_empty() {
            return false;
        }
        if self.sel.len() > 1 {
            // Find the closest part to use as the reference.
            let saved = std::mem::take(&mut self.sel);
            self.select_element(ALL_TYPES as i32, eval);
            let r = self.sel.first().copied();
            self.sel = saved;
            let Some(r) = r.filter(|r| self.sel.contains(r)) else {
                self.wprintf("Put cursor close to the reference element.");
                return false;
            };
            if let Some(k) = self.sel.iter().position(|&x| x == r) {
                self.sel.swap(0, k);
            }
        }
        let Some(i) = self.editpart() else {
            return false;
        };
        let Some(e) = self.part_ref(i).cloned() else {
            return false;
        };
        let save = self.save;
        match &e.kind {
            Kind::Label(_) => self.start_etext(p, eval),
            Kind::Instance(_) | Kind::Graphic(_) => {
                if self.sel.len() == 1 {
                    self.unselect_all();
                }
                false
            }
            _ => {
                if !self.live_begin("Edit") {
                    return false;
                }
                let boxedit = self.settings.boxedit;
                let mut d = EditData::default();
                // points inside the selection box stay part of the edit (pathedit)
                let area: Vec<Vec<Cyc>> = self.tool.selcycles.get(&i).cloned().unwrap_or_default();
                let mut others: std::collections::HashMap<usize, Vec<Vec<Cyc>>> =
                    std::collections::HashMap::new();
                for &k in self.sel.iter().skip(1) {
                    let Some(mut c) = self.tool.selcycles.get(&k).cloned() else {
                        continue;
                    };
                    if let Some(Kind::Polygon(pp)) = self.part_ref(k).map(|x| &x.kind) {
                        if let Some(c0) = c.first_mut() {
                            findconstrained(&pp.points, pp.style, c0, boxedit);
                        }
                    }
                    others.insert(k, c);
                }
                self.tool.edit_others = others;
                let (mode, warp) = match &e.kind {
                    Kind::Polygon(poly) => {
                        let cycle = closepoint(&poly.points, save);
                        let mut c = area.first().cloned().unwrap_or_default();
                        addcycle(&mut c, cycle as i16, 0);
                        makerefcycle(&mut c, cycle as i16);
                        findconstrained(&poly.points, poly.style, &mut c, boxedit);
                        d.cycles.push(c);
                        (EPOLY_MODE, poly.points.get(cycle).copied())
                    }
                    Kind::Spline(s) => {
                        let cycle: i16 =
                            if wirelength(s.ctrl[0], save) < wirelength(s.ctrl[3], save) {
                                0
                            } else {
                                3
                            };
                        let mut c = area.first().cloned().unwrap_or_default();
                        addcycle(&mut c, cycle, 0);
                        makerefcycle(&mut c, cycle);
                        d.cycles.push(c);
                        (ESPLINE_MODE, s.ctrl.get(cycle as usize).copied())
                    }
                    Kind::Arc(a) => {
                        let tlen = wirelength(save, a.position) as f32;
                        let r = (a.radius as i32).abs() as f32;
                        let curpt = if tlen > 0.0 {
                            Point::new(
                                (a.position.x as f32
                                    + r / tlen * (save.x as f32 - a.position.x as f32))
                                    as i16,
                                (a.position.y as f32
                                    + a.yaxis as f32 / tlen * (save.y as f32 - a.position.y as f32))
                                    as i16,
                            )
                        } else {
                            warparccycle(a, 0)
                        };
                        d.cycles.push(vec![Cyc {
                            number: 0,
                            flags: EDITX | EDITY,
                        }]);
                        self.tool.saveratio = if a.radius != 0 {
                            a.yaxis as f64 / r as f64
                        } else {
                            1.0
                        };
                        self.save = curpt;
                        (EARC_MODE, Some(curpt))
                    }
                    Kind::Path(path) => {
                        let mut best: Option<(usize, i16, i32)> = None;
                        for (k, part) in path.parts.iter().enumerate() {
                            let (cycle, dist) = match &part.kind {
                                Kind::Polygon(pp) => {
                                    let c = closepoint(&pp.points, save);
                                    (
                                        c as i16,
                                        pp.points
                                            .get(c)
                                            .map(|q| wirelength(*q, save))
                                            .unwrap_or(i32::MAX),
                                    )
                                }
                                Kind::Spline(s) => {
                                    let c: i16 = if wirelength(s.ctrl[0], save)
                                        < wirelength(s.ctrl[3], save)
                                    {
                                        0
                                    } else {
                                        3
                                    };
                                    (c, wirelength(s.ctrl[c as usize], save))
                                }
                                _ => continue,
                            };
                            if dist < 1_000_000 && best.is_none_or(|b| dist < b.2) {
                                best = Some((k, cycle, dist));
                            }
                        }
                        let Some((k, cycle, _)) = best else {
                            self.live_cancel();
                            return false;
                        };
                        d.cycles = vec![Vec::new(); path.parts.len()];
                        for (k, c) in area.iter().enumerate() {
                            if let Some(dc) = d.cycles.get_mut(k) {
                                *dc = c.clone();
                            }
                        }
                        let mut warp = None;
                        if let Some(c) = d.cycles.get_mut(k) {
                            addcycle(c, cycle, 0);
                            makerefcycle(c, cycle);
                            match path.parts.get(k).map(|x| &x.kind) {
                                Some(Kind::Polygon(pp)) => {
                                    findconstrained(&pp.points, pp.style, c, boxedit);
                                    warp = pp.points.get(cycle as usize).copied();
                                }
                                Some(Kind::Spline(s)) => warp = s.ctrl.get(cycle as usize).copied(),
                                _ => {}
                            }
                        }
                        updatepath(path, &mut d.cycles, boxedit);
                        (EPATH_MODE, warp)
                    }
                    _ => {
                        self.live_cancel();
                        return false;
                    }
                };
                d.stack.push(e.clone());
                self.tool.edit = Some(d);
                self.tool.origin = save;
                self.tool.warp = warp;
                if mode != EARC_MODE {
                    if let Some(w) = warp {
                        self.save = w;
                    }
                }
                self.eventmode = mode;
                true
            }
        }
    }

    // ------------------------------------------------------------------ move / copy

    /// `drag`: move the dragged elements with the pointer.
    // Ported from xcircuit src/events.c (drag)
    pub(crate) fn drag(&mut self, p: Point) {
        if self.tool.live.is_none() {
            return;
        }
        let u = self.snap(p);
        let dx = u.x.wrapping_sub(self.save.x);
        let dy = u.y.wrapping_sub(self.save.y);
        if dx == 0 && dy == 0 {
            return;
        }
        self.save = u;
        self.placeselects(dx, dy, u);
    }

    /// The "Move" function: drag the selection (or the element at the pointer).
    // Ported from xcircuit src/events.c (functiondispatch XCF_Move)
    pub(crate) fn start_move(&mut self, eval: &mut dyn ExprEval) -> bool {
        if self.sel.is_empty() {
            self.select_element(ALL_TYPES as i32, eval);
        }
        if self.sel.is_empty() || !self.hierstack.is_empty() {
            return false;
        }
        if !self.live_begin("Move") {
            return false;
        }
        self.save = self.snap(self.save);
        self.tool.origin = self.save;
        self.eventmode = MOVE_MODE;
        self.select_connected_pins();
        true
    }

    /// `copy_op`: start copying, place a copy and continue, finish or cancel.
    // Ported from xcircuit src/events.c (copy_op, createcopies, copydrag)
    pub(crate) fn copy_op(&mut self, op: Op, p: Point, eval: &mut dyn ExprEval) -> bool {
        if op == Op::Start {
            self.save = p;
            if self.sel.is_empty() {
                self.select_element(ALL_TYPES as i32, eval);
            }
            if self.sel.is_empty() || !self.hierstack.is_empty() {
                return false;
            }
            if !self.live_begin("Copy") {
                return false;
            }
            self.copy_selection(eval);
            if self.sel.is_empty() {
                self.live_cancel();
                return false;
            }
            self.eventmode = COPY_MODE;
            return true;
        }
        self.eventmode = NORMAL_MODE;
        self.save = self.snap(self.save);
        match op {
            Op::Cancel => {
                self.live_cancel();
                self.sel.clear();
            }
            Op::ContinueCopy | Op::Continue => {
                let label = self.tool.live.as_ref().map(|l| l.label).unwrap_or("Copy");
                let placed = self.live_commit(&[], eval);
                if placed.is_empty() {
                    return false;
                }
                self.sel = placed;
                if !self.live_begin(label) {
                    return false;
                }
                self.copy_selection(eval);
                self.eventmode = COPY_MODE;
            }
            _ => {
                self.live_commit(&[], eval);
                self.unselect_all();
            }
        }
        true
    }

    /// Place an instance of a library object at `p`: it follows the pointer in the move
    /// mode (or, with `copy`, the copy mode) until placed.
    // Ported from xcircuit src/libraries.c (catalog_op XCF_Library_Pop, XCF_Library_Copy)
    pub(crate) fn place_instance(
        &mut self,
        name: &str,
        copy: bool,
        p: Point,
        eval: &mut dyn ExprEval,
    ) -> bool {
        if self.eventmode != NORMAL_MODE {
            return false;
        }
        let Some((_, inst)) = self.name_to_object(name) else {
            self.wprintf(format!("No object named \"{name}\""));
            return false;
        };
        let pos = self.snap(p);
        let mut e = self.new_instance(&inst, pos);
        if let Kind::Instance(i) = &mut e.kind {
            rxc_text::bbox::calcbboxinst(&mut self.doc, i, eval);
        }
        if !self.begin_new(if copy { "Copy" } else { "Place" }, e) {
            return false;
        }
        self.save = pos;
        self.tool.origin = pos;
        self.eventmode = if copy { COPY_MODE } else { MOVE_MODE };
        true
    }

    // ------------------------------------------------------------------ misc functions

    /// `deletebutton`
    pub(crate) fn deletebutton(&mut self, eval: &mut dyn ExprEval) -> bool {
        if self.sel.is_empty() {
            self.select_element(ALL_TYPES as i32, eval);
        }
        if self.sel.is_empty() {
            return false;
        }
        self.atomic("Delete", Undo::Record, |e| {
            e.delete_command(eval);
            Ok(())
        })
        .is_ok()
    }

    /// `snapelement`: move the selected elements onto the snap grid.
    // Ported from xcircuit src/events.c (snapelement)
    pub(crate) fn snapelement(&mut self, eval: &mut dyn ExprEval) -> bool {
        let pre = !self.sel.is_empty();
        if !pre {
            self.select_element(ALL_TYPES as i32, eval);
        }
        if self.sel.is_empty() {
            return false;
        }
        let ss = self
            .doc
            .pages
            .get(self.doc.page)
            .map(|p| p.snapspace)
            .unwrap_or(16.0);
        let snapto = self.settings.snapto;
        let live = self.eventmode != NORMAL_MODE;
        let run = |e: &mut Engine| {
            for i in e.sel.clone() {
                let Some(mut el) = e.top_part(i).cloned() else {
                    continue;
                };
                match &mut el.kind {
                    Kind::Instance(x) => x.position = e.snap(x.position),
                    Kind::Graphic(x) => x.position = e.snap(x.position),
                    Kind::Label(x) => x.position = e.snap(x.position),
                    Kind::Polygon(x) => {
                        for q in &mut x.points {
                            *q = e.snap(*q);
                        }
                    }
                    Kind::Arc(a) => {
                        a.position = e.snap(a.position);
                        if snapto && ss != 0.0 && ss.is_finite() {
                            a.radius = ((a.radius as f32 / ss) * ss) as i16;
                            a.yaxis = ((a.yaxis as f32 / ss) * ss) as i16;
                        }
                        a.calc();
                    }
                    Kind::Spline(s) => {
                        for q in &mut s.ctrl {
                            *q = e.snap(*q);
                        }
                        s.calc();
                    }
                    Kind::Path(_) => {}
                }
                if let Some(slot) = e.top_part_mut(i) {
                    *slot = el;
                }
            }
        };
        if live {
            run(self);
        } else {
            let _ = self.atomic("Snap", Undo::Record, |e| {
                run(e);
                e.calcbbox_top(eval);
                Ok(())
            });
            if !pre {
                self.unselect_all();
            }
        }
        true
    }

    /// `setsnap`: double or halve the snap spacing of the page.
    // Ported from xcircuit src/events.c (setsnap)
    pub(crate) fn setsnap(&mut self, direction: i32) -> bool {
        let pg = self.doc.page;
        let Some(old) = self.doc.pages.get(pg).map(|p| p.snapspace) else {
            return false;
        };
        let new = if direction > 0 {
            old * 2.0
        } else if old >= 2.0 {
            old / 2.0
        } else {
            self.wprintf(format!("Snap space at minimum value of {old}"));
            old
        };
        if new != old && new.is_finite() && new < 32768.0 {
            let _ = self.atomic("Snap spacing", Undo::Record, |e| {
                if let Some(p) = e.doc.pages.get_mut(pg) {
                    p.snapspace = new;
                }
                Ok(())
            });
            self.wprintf(format!("Snap spacing set to {new}"));
        }
        true
    }

    /// `drawdot`: a "dot" instance (or a small filled circle) at `p`.
    // Ported from xcircuit src/elements.c (drawdot), src/events.c (finddot)
    pub(crate) fn drawdot(&mut self, p: Point, eval: &mut dyn ExprEval) -> bool {
        let dot = self.name_to_object("dot").map(|(_, i)| i);
        self.atomic("Dot", Undo::Record, |e| {
            let el = match &dot {
                Some(inst) => e.new_instance(inst, p),
                None => {
                    let mut a = Arc {
                        style: FILLED | FILLSOLID | NOBORDER,
                        width: 1.0,
                        radius: 6,
                        yaxis: 6,
                        angle1: 0.0,
                        angle2: 360.0,
                        position: p,
                        points: Vec::new(),
                    };
                    a.calc();
                    Element::new(e.settings.color, Kind::Arc(a))
                }
            };
            e.add_to_top(el, eval)?;
            Ok(())
        })
        .is_ok()
    }

    /// The "Rescale" function: start the interactive rescale box.
    pub(crate) fn start_rescale(&mut self, eval: &mut dyn ExprEval) -> bool {
        let mask = LABEL | OBJINST | GRAPHIC;
        if self.sel.is_empty() {
            self.select_element(mask as i32, eval);
        }
        let n = self.sel.len();
        if !(0..n).any(|k| self.sel_type(k) & mask != 0) {
            return false;
        }
        self.eventmode = RESCALE_MODE;
        true
    }

    /// `UGetRescaleBox`: the new scale for the first selected element when its outline
    /// reaches `corner`, and that outline.
    // Ported from xcircuit src/functions.c (UGetRescaleBox)
    pub(crate) fn rescale_box(
        &mut self,
        corner: Point,
        eval: &mut dyn ExprEval,
    ) -> (f32, Vec<Point>) {
        let Some(i) = self.sel.first().copied() else {
            return (0.0, Vec::new());
        };
        let Some(e) = self.top_part(i).cloned() else {
            return (0.0, Vec::new());
        };
        let params = self
            .top_obj()
            .and_then(|o| self.doc.obj(o))
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let snapto = self.settings.snapto;
        let snapstep = self.page_snapstep();
        let doc = &self.doc;
        let ctx = rxc_model::params::ParamCtx {
            objparams: &params,
            inst: None,
        };
        let (position, scale) = match &e.kind {
            Kind::Label(l) => (l.position, l.scale),
            Kind::Graphic(g) => (g.position, g.scale),
            Kind::Instance(x) => (x.position, x.scale),
            _ => return (0.0, Vec::new()),
        };
        let outline = |s: f32, ev: &mut dyn ExprEval| -> Vec<Point> {
            match &e.kind {
                Kind::Label(l) => {
                    let mut l2 = l.clone();
                    l2.scale = s;
                    rxc_text::bbox::labelbbox(doc, &l2, &ctx, ev).into()
                }
                Kind::Graphic(g) => {
                    let mut g2 = g.clone();
                    g2.scale = s;
                    rxc_text::bbox::graphicbbox(doc, &g2).into()
                }
                Kind::Instance(x) => {
                    let mut x2 = x.clone();
                    x2.scale = s;
                    rxc_text::bbox::objinstbbox(&x2, 0).into()
                }
                _ => Vec::new(),
            }
        };
        rescale_calc(&outline, position, scale, corner, snapto, snapstep, eval)
    }

    fn page_snapstep(&self) -> f32 {
        self.doc
            .pages
            .get(self.doc.page)
            .map(|p| {
                if p.snapspace != 0.0 {
                    2.0 * p.gridspace / p.snapspace
                } else {
                    0.0
                }
            })
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(4.0)
    }

    /// `elementrescale`
    // Ported from xcircuit src/events.c (elementrescale)
    pub(crate) fn elementrescale(&mut self, s: f32, eval: &mut dyn ExprEval) {
        for i in self.sel.clone() {
            match self.top_part_mut(i).map(|e| &mut e.kind) {
                Some(Kind::Label(l)) => l.scale = s,
                Some(Kind::Instance(x)) => x.scale = s,
                Some(Kind::Graphic(g)) => g.scale = s,
                _ => {}
            }
        }
        if let Some(o) = self.top_obj() {
            self.incr_changes(o);
        }
        self.calcbbox_top(eval);
    }
}

/// The scale computation of `UGetRescaleBox` for an outline function.
fn rescale_calc(
    outline: &dyn Fn(f32, &mut dyn ExprEval) -> Vec<Point>,
    position: Point,
    scale: f32,
    corner: Point,
    snapto: bool,
    snapstep: f32,
    eval: &mut dyn ExprEval,
) -> (f32, Vec<Point>) {
    let mut pts = outline(scale, eval);
    if pts.len() < 4 {
        return (0.0, Vec::new());
    }
    let mut mindist = i64::MAX;
    for k in 0..4 {
        if let (Some(a), Some(b)) = (pts.get(k), pts.get((k + 1) % 4)) {
            mindist = mindist.min(find_dist(*a, *b, corner));
        }
    }
    let mut refdist = wirelength(corner, position) as i64;
    let mut mindist = (mindist.unsigned_abs() as f64).sqrt() as i64;
    let boxpts = [pts[0], pts[1], pts[2], pts[3]]; // length checked above
    if !super::select::test_insideness(corner.x as i32, corner.y as i32, &boxpts) {
        mindist = -mindist;
    }
    if refdist == mindist {
        refdist = 1 - mindist;
    }
    let sabs = scale.abs();
    let den = (refdist + mindist) as f32;
    if den == 0.0 {
        return (0.0, Vec::new());
    }
    let mut newscale = (sabs * refdist as f32 / den).abs();
    if newscale > 10.0 * sabs {
        newscale = 10.0 * sabs;
    }
    if snapto {
        newscale = ((newscale * snapstep) as i32) as f32 / snapstep;
        if newscale < 1.0 / snapstep {
            newscale = 1.0 / snapstep;
        }
    } else if newscale < 0.1 * sabs {
        newscale = 0.1 * sabs;
    }
    if !newscale.is_finite() {
        return (0.0, Vec::new());
    }
    let signed = if scale < 0.0 { -newscale } else { newscale };
    pts = outline(signed, eval);
    (signed, pts)
}

/// `closepoint`: index of the polygon point closest to `p`.
// Ported from xcircuit src/functions.c (closepointdistance)
pub(crate) fn closepoint(points: &[Point], p: Point) -> usize {
    let mut best = 0usize;
    let mut mind = i32::MAX;
    for (k, q) in points.iter().enumerate() {
        let d = wirelength(*q, p);
        if d < mind {
            mind = d;
            best = k;
        }
    }
    best
}
