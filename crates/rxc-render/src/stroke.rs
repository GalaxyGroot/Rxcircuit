// SPDX-License-Identifier: MIT
//! Stroking: a polyline becomes a set of polygons (segment quads, joins, caps) that,
//! filled together with the nonzero rule, cover the stroke. Every polygon is emitted
//! with the same orientation, so overlaps add up instead of cancelling.

use crate::canvas::P;

/// Line cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

/// Line join.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Bevel,
    Miter,
    Round,
}

/// Stroke parameters (device units).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    /// On and off lengths.
    pub dash: Option<[f32; 2]>,
}

/// Cairo's default miter limit.
const MITER_LIMIT: f32 = 10.0;
/// More dashes than this and the line is drawn solid.
const MAX_DASHES: f32 = 200_000.0;

fn push_oriented(out: &mut Vec<Vec<P>>, mut poly: Vec<P>) {
    let mut area = 0.0f32;
    for (i, a) in poly.iter().enumerate() {
        let b = poly.get(i + 1).or(poly.first()).copied().unwrap_or(*a);
        area += a.x * b.y - b.x * a.y;
    }
    if area < 0.0 {
        poly.reverse();
    }
    if area != 0.0 {
        out.push(poly);
    }
}

/// A circle as a polygon.
pub fn circle(c: P, r: f32) -> Vec<P> {
    let n = ((r.max(0.0).sqrt() * 6.0) as usize).clamp(8, 128);
    (0..n)
        .map(|i| {
            let t = i as f32 * std::f32::consts::TAU / n as f32;
            P::new(c.x + r * t.cos(), c.y + r * t.sin())
        })
        .collect()
}

fn sub(a: P, b: P) -> P {
    P::new(a.x - b.x, a.y - b.y)
}

fn len(a: P) -> f32 {
    (a.x * a.x + a.y * a.y).sqrt()
}

/// Stroke `path` (closed if `closed`) and append the polygons to `out`.
pub fn stroke(path: &[P], closed: bool, st: &StrokeStyle, out: &mut Vec<Vec<P>>) {
    let w = st.width;
    if !(w.is_finite() && w > 0.0) {
        return;
    }
    let mut pts: Vec<P> = Vec::with_capacity(path.len());
    for p in path {
        if !p.x.is_finite() || !p.y.is_finite() {
            return;
        }
        if pts.last().is_none_or(|q| len(sub(*p, *q)) > 1e-4) {
            pts.push(*p);
        }
    }
    let mut closed = closed;
    if closed && pts.len() > 2 {
        if let (Some(f), Some(l)) = (pts.first(), pts.last()) {
            if len(sub(*f, *l)) <= 1e-4 {
                pts.pop();
            }
        }
    }
    if pts.len() < 3 {
        closed = closed && pts.len() == 2;
    }
    if let Some([on, off]) = st.dash {
        let total: f32 = segments(&pts, closed).map(|(a, b)| len(sub(b, a))).sum();
        let period = on + off;
        if on > 0.0 && off >= 0.0 && period > 0.0 && total / period < MAX_DASHES {
            let solid = StrokeStyle { dash: None, ..*st };
            for piece in dashes(&pts, closed, on, off) {
                stroke_solid(&piece, false, &solid, out);
            }
            return;
        }
    }
    stroke_solid(&pts, closed, st, out);
}

fn segments(pts: &[P], closed: bool) -> impl Iterator<Item = (P, P)> + '_ {
    let n = pts.len();
    let m = if closed && n > 1 {
        n
    } else {
        n.saturating_sub(1)
    };
    (0..m).filter_map(move |i| Some((*pts.get(i)?, *pts.get((i + 1) % n)?)))
}

fn dashes(pts: &[P], closed: bool, on: f32, off: f32) -> Vec<Vec<P>> {
    let mut pieces = Vec::new();
    let mut cur: Vec<P> = Vec::new();
    let mut is_on = true;
    let mut rem = on;
    if let Some(p) = pts.first() {
        cur.push(*p);
    }
    for (a, b) in segments(pts, closed) {
        let l = len(sub(b, a));
        let mut t0 = 0.0f32;
        while l - t0 > rem {
            t0 += rem;
            let f = t0 / l;
            let q = P::new(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f);
            if is_on {
                cur.push(q);
                pieces.push(std::mem::take(&mut cur));
            } else {
                cur = vec![q];
            }
            is_on = !is_on;
            rem = if is_on { on } else { off };
        }
        rem -= l - t0;
        if is_on {
            cur.push(b);
        }
    }
    if is_on && cur.len() >= 2 {
        pieces.push(cur);
    }
    pieces
}

fn stroke_solid(pts: &[P], closed: bool, st: &StrokeStyle, out: &mut Vec<Vec<P>>) {
    let h = st.width / 2.0;
    let n = pts.len();
    let Some(&first) = pts.first() else { return };
    if n == 1 {
        match st.cap {
            Cap::Round => push_oriented(out, circle(first, h)),
            Cap::Square => push_oriented(
                out,
                vec![
                    P::new(first.x - h, first.y - h),
                    P::new(first.x + h, first.y - h),
                    P::new(first.x + h, first.y + h),
                    P::new(first.x - h, first.y + h),
                ],
            ),
            Cap::Butt => {}
        }
        return;
    }
    let segs: Vec<(P, P, P)> = segments(pts, closed)
        .map(|(a, b)| {
            let d = sub(b, a);
            let l = len(d).max(1e-12);
            (a, b, P::new(d.x / l, d.y / l))
        })
        .collect();
    for (i, &(a, b, d)) in segs.iter().enumerate() {
        let nrm = P::new(-d.y * h, d.x * h);
        let (mut a, mut b) = (a, b);
        if !closed && st.cap == Cap::Square {
            if i == 0 {
                a = P::new(a.x - d.x * h, a.y - d.y * h);
            }
            if i + 1 == segs.len() {
                b = P::new(b.x + d.x * h, b.y + d.y * h);
            }
        }
        push_oriented(
            out,
            vec![
                P::new(a.x + nrm.x, a.y + nrm.y),
                P::new(b.x + nrm.x, b.y + nrm.y),
                P::new(b.x - nrm.x, b.y - nrm.y),
                P::new(a.x - nrm.x, a.y - nrm.y),
            ],
        );
    }
    // Joins between consecutive segments.
    let nj = if closed {
        segs.len()
    } else {
        segs.len().saturating_sub(1)
    };
    for i in 0..nj {
        let (Some(&(_, p, d1)), Some(&(_, _, d2))) = (segs.get(i), segs.get((i + 1) % segs.len()))
        else {
            continue;
        };
        join(out, p, d1, d2, h, st.join);
    }
    if !closed && st.cap == Cap::Round {
        push_oriented(out, circle(first, h));
        if let Some(l) = pts.last() {
            push_oriented(out, circle(*l, h));
        }
    }
}

fn join(out: &mut Vec<Vec<P>>, p: P, d1: P, d2: P, h: f32, kind: Join) {
    let cross = d1.x * d2.y - d1.y * d2.x;
    let dot = d1.x * d2.x + d1.y * d2.y;
    if cross.abs() < 1e-6 && dot > 0.0 {
        return;
    }
    let n1 = P::new(-d1.y * h, d1.x * h);
    let n2 = P::new(-d2.y * h, d2.x * h);
    if kind == Join::Round {
        push_oriented(out, circle(p, h));
        return;
    }
    for s in [1.0f32, -1.0] {
        push_oriented(
            out,
            vec![
                p,
                P::new(p.x + s * n1.x, p.y + s * n1.y),
                P::new(p.x + s * n2.x, p.y + s * n2.y),
            ],
        );
    }
    if kind == Join::Miter && 1.0 + dot > 1e-6 {
        let s = if cross > 0.0 { -1.0 } else { 1.0 };
        let m = P::new((n1.x + n2.x) / (1.0 + dot), (n1.y + n2.y) / (1.0 + dot));
        if len(m) <= MITER_LIMIT * h {
            push_oriented(
                out,
                vec![
                    p,
                    P::new(p.x + s * n1.x, p.y + s * n1.y),
                    P::new(p.x + s * m.x, p.y + s * m.y),
                    P::new(p.x + s * n2.x, p.y + s * n2.y),
                ],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;

    fn style(cap: Cap, join: Join, dash: Option<[f32; 2]>) -> StrokeStyle {
        StrokeStyle {
            width: 4.0,
            cap,
            join,
            dash,
        }
    }

    #[test]
    fn caps_and_joins() {
        let mut c = Canvas::new(40, 40);
        let mut polys = Vec::new();
        let path = [P::new(10.0, 10.0), P::new(30.0, 10.0), P::new(30.0, 30.0)];
        stroke(
            &path,
            false,
            &style(Cap::Square, Join::Miter, None),
            &mut polys,
        );
        c.fill(&polys, [0, 0, 0], 1.0, None);
        // Square cap extends past the start; miter fills the outer corner.
        assert_eq!(c.img.pixel(8, 10).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(31, 8).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(20, 20).map(|p| p[0]), Some(255));
        // Overlapping parts do not cancel.
        assert_eq!(c.img.pixel(30, 10).map(|p| p[0]), Some(0));
    }

    #[test]
    fn dashes_alternate() {
        let mut c = Canvas::new(60, 10);
        let mut polys = Vec::new();
        let path = [P::new(0.0, 5.0), P::new(60.0, 5.0)];
        stroke(
            &path,
            false,
            &style(Cap::Butt, Join::Bevel, Some([10.0, 10.0])),
            &mut polys,
        );
        c.fill(&polys, [0, 0, 0], 1.0, None);
        assert_eq!(c.img.pixel(5, 5).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(15, 5).map(|p| p[0]), Some(255));
        assert_eq!(c.img.pixel(25, 5).map(|p| p[0]), Some(0));
    }

    #[test]
    fn degenerate() {
        let mut polys = Vec::new();
        let st = style(Cap::Round, Join::Bevel, Some([0.0, 0.0]));
        stroke(&[], false, &st, &mut polys);
        stroke(&[P::new(1.0, 1.0)], true, &st, &mut polys);
        stroke(
            &[P::new(f32::NAN, 1.0), P::new(1.0, 1.0)],
            true,
            &st,
            &mut polys,
        );
        let tiny = style(Cap::Butt, Join::Bevel, Some([1e-9, 1e-9]));
        stroke(
            &[P::new(0.0, 0.0), P::new(1e6, 0.0)],
            false,
            &tiny,
            &mut polys,
        );
        assert_eq!(polys.len(), 2);
    }
}
