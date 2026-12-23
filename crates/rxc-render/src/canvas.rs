// SPDX-License-Identifier: MIT
//! Anti-aliased polygon rasterizer (nonzero winding; scanlines with exact horizontal
//! coverage and 5 sub-scanlines per row)
//! and source-over compositing into an RGBA8 [`Image`].

use crate::png::Image;

/// Device-space point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f32,
    pub y: f32,
}

impl P {
    pub const fn new(x: f32, y: f32) -> P {
        P { x, y }
    }
}

/// Sub-scanlines per pixel row (vertical anti-aliasing; horizontal coverage is exact).
const SUB: usize = 5;
/// Coordinates are clamped to this range before rasterizing.
const COORD_LIMIT: f32 = 1.0e7;

/// Per-pixel coverage (0..=255) restricting drawing, the size of the canvas.
#[derive(Clone, Debug)]
pub struct Mask {
    pub data: Vec<u8>,
}

/// A drawing surface.
pub struct Canvas {
    pub img: Image,
}

struct Edge {
    p0: P,
    p1: P,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Canvas {
        Canvas {
            img: Image::new(width, height, [255, 255, 255, 255]),
        }
    }

    pub fn width(&self) -> usize {
        self.img.width as usize
    }

    pub fn height(&self) -> usize {
        self.img.height as usize
    }

    /// Coverage of the union (nonzero rule) of `polys`, given to `f(x, y, coverage)` for
    /// every pixel with coverage > 0.
    fn coverage(w: usize, h: usize, polys: &[Vec<P>], f: &mut dyn FnMut(usize, usize, f32)) {
        if w == 0 || h == 0 {
            return;
        }
        let mut edges = Vec::new();
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for poly in polys {
            if poly.len() < 2 || poly.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
                continue;
            }
            for (i, a) in poly.iter().enumerate() {
                let b = poly.get(i + 1).or(poly.first()).copied().unwrap_or(*a);
                let c = |p: P| {
                    P::new(
                        p.x.clamp(-COORD_LIMIT, COORD_LIMIT),
                        p.y.clamp(-COORD_LIMIT, COORD_LIMIT),
                    )
                };
                let (a, b) = (c(*a), c(b));
                minx = minx.min(a.x);
                maxx = maxx.max(a.x);
                miny = miny.min(a.y);
                maxy = maxy.max(a.y);
                if a.y != b.y {
                    edges.push(Edge { p0: a, p1: b });
                }
            }
        }
        if edges.is_empty() {
            return;
        }
        let x0 = minx.floor().max(0.0) as usize;
        let x1 = (maxx.ceil().max(0.0) as usize).min(w);
        let y0 = miny.floor().max(0.0) as usize;
        let y1 = (maxy.ceil().max(0.0) as usize).min(h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let bw = x1 - x0;
        // Edges as (top, bottom, x at top, dx/dy, direction), sorted by top.
        let mut es: Vec<(f32, f32, f32, f32, i32)> = edges
            .iter()
            .map(|e| {
                let (t, b, dir) = if e.p0.y < e.p1.y {
                    (e.p0, e.p1, 1)
                } else {
                    (e.p1, e.p0, -1)
                };
                let dxdy = (b.x - t.x) / (b.y - t.y);
                (t.y, b.y, t.x - x0 as f32, dxdy, dir)
            })
            .collect();
        es.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut next = 0usize;
        let mut active: Vec<usize> = Vec::new();
        let mut cover = vec![0f32; bw + 1];
        let mut full = vec![0f32; bw + 2];
        let mut xs: Vec<(f32, i32)> = Vec::new();
        let wt = 1.0 / SUB as f32;
        let bwf = bw as f32;
        for y in y0..y1 {
            let (top, bot) = (y as f32, (y + 1) as f32);
            active.retain(|&i| es.get(i).is_some_and(|e| e.1 > top));
            while let Some(e) = es.get(next) {
                if e.0 >= bot {
                    break;
                }
                if e.1 > top {
                    active.push(next);
                }
                next += 1;
            }
            if active.is_empty() {
                continue;
            }
            cover.iter_mut().for_each(|v| *v = 0.0);
            full.iter_mut().for_each(|v| *v = 0.0);
            for k in 0..SUB {
                let ys = top + (k as f32 + 0.5) * wt;
                xs.clear();
                for &i in &active {
                    let Some(&(t, b, x, dxdy, dir)) = es.get(i) else {
                        continue;
                    };
                    if t <= ys && ys < b {
                        xs.push(((x + (ys - t) * dxdy).clamp(-1.0, bwf + 1.0), dir));
                    }
                }
                xs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut wind = 0i32;
                let mut start = 0f32;
                for &(x, dir) in &xs {
                    let was = wind;
                    wind += dir;
                    if was == 0 && wind != 0 {
                        start = x;
                    } else if was != 0 && wind == 0 {
                        span(&mut cover, &mut full, start, x, bwf, wt);
                    }
                }
            }
            let mut run = 0f32;
            for cx in 0..bw {
                run += full.get(cx).copied().unwrap_or(0.0);
                let c = (run + cover.get(cx).copied().unwrap_or(0.0)).min(1.0);
                if c > 1.0 / 512.0 {
                    f(x0 + cx, y, c);
                }
            }
        }
    }

    /// Fill `polys` (nonzero rule) with `rgb` at opacity `alpha`, through `clip`.
    pub fn fill(&mut self, polys: &[Vec<P>], rgb: [u8; 3], alpha: f32, clip: Option<&Mask>) {
        let (w, h) = (self.width(), self.height());
        let alpha = alpha.clamp(0.0, 1.0);
        let data = &mut self.img.data;
        Self::coverage(w, h, polys, &mut |x, y, c| {
            let i = y * w + x;
            let mut a = c * alpha;
            if let Some(m) = clip {
                a *= m.data.get(i).copied().unwrap_or(0) as f32 / 255.0;
            }
            if a <= 0.0 {
                return;
            }
            if let Some(px) = data.get_mut(i * 4..i * 4 + 4) {
                for k in 0..3 {
                    let d = px[k] as f32;
                    px[k] = (d + (rgb[k] as f32 - d) * a + 0.5) as u8;
                }
                px[3] = 255;
            }
        });
    }

    /// A clip mask from `polys`, intersected with `prev`.
    pub fn mask(&self, polys: &[Vec<P>], prev: Option<&Mask>) -> Mask {
        let (w, h) = (self.width(), self.height());
        let mut data = vec![0u8; w * h];
        Self::coverage(w, h, polys, &mut |x, y, c| {
            if let Some(d) = data.get_mut(y * w + x) {
                *d = (c * 255.0 + 0.5) as u8;
            }
        });
        if let Some(p) = prev {
            for (d, q) in data.iter_mut().zip(&p.data) {
                *d = ((*d as u16 * *q as u16) / 255) as u8;
            }
        }
        Mask { data }
    }
}

/// Add the horizontal span `xa..xb` (clipped to `0..bw`) with weight `wt`: partial
/// pixels into `cover`, fully covered runs as a difference array in `full`.
fn span(cover: &mut [f32], full: &mut [f32], xa: f32, xb: f32, bw: f32, wt: f32) {
    let (xa, xb) = (xa.clamp(0.0, bw), xb.clamp(0.0, bw));
    if xb <= xa {
        return;
    }
    let ia = xa.floor() as usize;
    let ib = xb.floor() as usize;
    let add = |v: &mut [f32], i: usize, d: f32| {
        if let Some(c) = v.get_mut(i) {
            *c += d;
        }
    };
    if ia == ib {
        add(cover, ia, (xb - xa) * wt);
        return;
    }
    add(cover, ia, (ia as f32 + 1.0 - xa) * wt);
    if ib > ia + 1 {
        add(full, ia + 1, wt);
        add(full, ib, -wt);
    }
    add(cover, ib, (xb - ib as f32) * wt);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<P> {
        vec![
            P::new(x0, y0),
            P::new(x1, y0),
            P::new(x1, y1),
            P::new(x0, y1),
        ]
    }

    #[test]
    fn fills_rect_exactly() {
        let mut c = Canvas::new(10, 10);
        c.fill(&[rect(2.0, 2.0, 5.5, 4.0)], [0, 0, 0], 1.0, None);
        assert_eq!(c.img.pixel(3, 3), Some([0, 0, 0, 255]));
        assert_eq!(c.img.pixel(5, 3).map(|p| p[0]), Some(128));
        assert_eq!(c.img.pixel(6, 3), Some([255, 255, 255, 255]));
        assert_eq!(c.img.pixel(3, 4), Some([255, 255, 255, 255]));
    }

    #[test]
    fn nonzero_union_and_clipping() {
        let mut c = Canvas::new(8, 8);
        // Overlapping, same orientation: union. Partly outside the canvas.
        c.fill(
            &[rect(-5.0, 1.0, 4.0, 3.0), rect(2.0, -3.0, 20.0, 2.0)],
            [0, 0, 0],
            1.0,
            None,
        );
        assert_eq!(c.img.pixel(0, 1).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(3, 1).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(7, 0).map(|p| p[0]), Some(0));
        assert_eq!(c.img.pixel(7, 4).map(|p| p[0]), Some(255));
        // Junk input does not crash.
        c.fill(
            &[vec![
                P::new(f32::NAN, 0.0),
                P::new(1.0, 1.0),
                P::new(0.0, 5.0),
            ]],
            [0, 0, 0],
            1.0,
            None,
        );
        c.fill(&[rect(-1e30, -1e30, 1e30, 1e30)], [9, 9, 9], 1.0, None);
        assert_eq!(c.img.pixel(4, 4).map(|p| p[0]), Some(9));
    }
}
