// SPDX-License-Identifier: MIT
//! Anti-aliased polygon rasterizer (nonzero winding; scanlines with exact horizontal
//! coverage and 5 sub-scanlines per row)
//! and source-over compositing into an RGBA8 [`Image`].
//!
//! Work is done on a band of rows at a time ([`Band`]), so that several threads can draw
//! one picture; the result does not depend on how the rows are divided.

use crate::png::Image;
use std::ops::Range;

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

/// Polygons, their points in one list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polys {
    pts: Vec<P>,
    /// The end of each polygon in `pts`.
    ends: Vec<usize>,
}

impl Polys {
    pub fn clear(&mut self) {
        self.pts.clear();
        self.ends.clear();
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub fn push(&mut self, poly: &[P]) {
        self.pts.extend_from_slice(poly);
        self.ends.push(self.pts.len());
    }

    /// Add a polygon turned so that its area is positive; one without area is left out.
    pub fn push_oriented(&mut self, poly: impl IntoIterator<Item = P>) {
        let start = self.pts.len();
        self.pts.extend(poly);
        let Some(new) = self.pts.get_mut(start..) else {
            return;
        };
        let mut area = 0.0f32;
        for (i, a) in new.iter().enumerate() {
            let b = new.get(i + 1).or(new.first()).copied().unwrap_or(*a);
            area += a.x * b.y - b.x * a.y;
        }
        if area < 0.0 {
            new.reverse();
        }
        if area != 0.0 {
            self.ends.push(self.pts.len());
        } else {
            self.pts.truncate(start);
        }
    }

    fn iter(&self) -> impl Iterator<Item = &[P]> {
        let mut start = 0;
        self.ends.iter().filter_map(move |&end| {
            let p = self.pts.get(start..end);
            start = end;
            p
        })
    }
}

impl<const N: usize> From<[Vec<P>; N]> for Polys {
    fn from(v: [Vec<P>; N]) -> Polys {
        let mut out = Polys::default();
        for p in &v {
            out.push(p);
        }
        out
    }
}

/// An edge: top, bottom, x at the top, dx/dy, direction.
#[derive(Clone, Copy)]
struct Edge {
    top: f32,
    bottom: f32,
    x: f32,
    dxdy: f32,
    dir: i32,
}

/// The rasterizer's working memory, kept from one shape to the next.
#[derive(Default)]
struct Scan {
    edges: Vec<Edge>,
    active: Vec<usize>,
    xs: Vec<(f32, i32)>,
    cells: Cells,
}

/// Coverage of one pixel row: partly covered pixels, fully covered runs as differences,
/// and which entries of either were written (one bit per pixel).
#[derive(Default)]
struct Cells {
    cover: Vec<f32>,
    full: Vec<f32>,
    used: Vec<u64>,
}

impl Cells {
    fn size(&mut self, n: usize) {
        if self.cover.len() < n {
            self.cover.resize(n, 0.0);
            self.full.resize(n, 0.0);
            self.used.resize(n / 64 + 1, 0);
        }
    }

    fn mark(&mut self, i: usize) {
        if let Some(u) = self.used.get_mut(i / 64) {
            *u |= 1 << (i % 64);
        }
    }

    fn add_cover(&mut self, i: usize, d: f32) {
        if let Some(c) = self.cover.get_mut(i) {
            *c += d;
        }
        self.mark(i);
    }

    fn add_full(&mut self, i: usize, d: f32) {
        if let Some(c) = self.full.get_mut(i) {
            *c += d;
        }
        self.mark(i);
    }

    /// Add the horizontal span `xa..xb` (clipped to `0..bw`) with weight `wt`.
    fn span(&mut self, xa: f32, xb: f32, bw: f32, wt: f32) {
        let (xa, xb) = (xa.clamp(0.0, bw), xb.clamp(0.0, bw));
        if xb <= xa {
            return;
        }
        let (ia, ib) = (xa as usize, xb as usize); // >= 0: rounds down
        if ia == ib {
            self.add_cover(ia, (xb - xa) * wt);
            return;
        }
        self.add_cover(ia, (ia as f32 + 1.0 - xa) * wt);
        if ib > ia + 1 {
            self.add_full(ia + 1, wt);
            self.add_full(ib, -wt);
        }
        self.add_cover(ib, (xb - ib as f32) * wt);
    }

    /// Give the row's coverage to `f` as runs of equal value, and clear it. Only entries
    /// that were written are looked at: between them the coverage does not change.
    fn take(&mut self, bw: usize, f: &mut impl FnMut(Range<usize>, f32)) {
        const MIN: f32 = 1.0 / 512.0;
        let mut run = 0f32;
        let mut pos = 0;
        let words = (bw / 64 + 1).min(self.used.len());
        for (w, word) in self.used.iter_mut().take(words).enumerate() {
            let mut bits = std::mem::take(word);
            while bits != 0 {
                let i = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let (Some(full), Some(cover)) = (self.full.get_mut(i), self.cover.get_mut(i))
                else {
                    continue;
                };
                let (full, cover) = (std::mem::take(full), std::mem::take(cover));
                if i >= bw {
                    continue;
                }
                if i > pos && run.min(1.0) > MIN {
                    f(pos..i, run.min(1.0));
                }
                run += full;
                let c = (run + cover).min(1.0);
                if c > MIN {
                    f(i..i + 1, c);
                }
                pos = i + 1;
            }
        }
        if bw > pos && run.min(1.0) > MIN {
            f(pos..bw, run.min(1.0));
        }
    }
}

impl Scan {
    /// Coverage of the union (nonzero rule) of `polys` on a picture `w` pixels wide,
    /// in `rows`, given to `f(x range, y, coverage)` where it is > 0.
    fn coverage(
        &mut self,
        w: usize,
        rows: Range<usize>,
        polys: &Polys,
        f: &mut impl FnMut(Range<usize>, usize, f32),
    ) {
        let Scan {
            edges,
            active,
            xs,
            cells,
        } = self;
        edges.clear();
        let (mut minx, mut miny, mut maxx, mut maxy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let (first, last) = (rows.start as f32, rows.end as f32);
        for poly in polys.iter() {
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
                let (t, b, dir) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
                // not level, and in these rows
                if t.y != b.y && b.y > first && t.y < last {
                    edges.push(Edge {
                        top: t.y,
                        bottom: b.y,
                        x: t.x,
                        dxdy: (b.x - t.x) / (b.y - t.y),
                        dir,
                    });
                }
            }
        }
        if edges.is_empty() {
            return;
        }
        let x0 = minx.floor().max(0.0) as usize;
        let x1 = (maxx.ceil().max(0.0) as usize).min(w);
        let y0 = (miny.floor().max(0.0) as usize).max(rows.start);
        let y1 = (maxy.ceil().max(0.0) as usize).min(rows.end);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let bw = x1 - x0;
        for e in edges.iter_mut() {
            e.x -= x0 as f32;
        }
        edges.sort_by(|a, b| a.top.total_cmp(&b.top));
        cells.size(bw + 2);
        active.clear();
        let mut next = 0usize;
        let wt = 1.0 / SUB as f32;
        let bwf = bw as f32;
        for y in y0..y1 {
            let (top, bot) = (y as f32, (y + 1) as f32);
            active.retain(|&i| edges.get(i).is_some_and(|e| e.bottom > top));
            while let Some(e) = edges.get(next) {
                if e.top >= bot {
                    break;
                }
                if e.bottom > top {
                    active.push(next);
                }
                next += 1;
            }
            if active.is_empty() {
                continue;
            }
            for k in 0..SUB {
                let ys = top + (k as f32 + 0.5) * wt;
                xs.clear();
                for &i in active.iter() {
                    let Some(e) = edges.get(i) else { continue };
                    if e.top <= ys && ys < e.bottom {
                        let x = (e.x + (ys - e.top) * e.dxdy).clamp(-1.0, bwf + 1.0);
                        xs.push((x, e.dir));
                    }
                }
                xs.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut wind = 0i32;
                let mut start = 0f32;
                for &(x, dir) in xs.iter() {
                    let was = wind;
                    wind += dir;
                    if was == 0 && wind != 0 {
                        start = x;
                    } else if was != 0 && wind == 0 {
                        cells.span(start, x, bwf, wt);
                    }
                }
            }
            cells.take(bw, &mut |r, c| f(x0 + r.start..x0 + r.end, y, c));
        }
    }
}

/// Some rows of a picture, to draw on.
pub struct Band<'a> {
    width: usize,
    rows: Range<usize>,
    /// RGBA8 pixels of `rows`.
    data: &'a mut [u8],
    scan: Scan,
}

impl<'a> Band<'a> {
    /// The rows from `first` on that `data` holds, of a picture `width` pixels wide.
    pub fn new(width: usize, first: usize, data: &'a mut [u8]) -> Band<'a> {
        let n = data.len() / (width * 4).max(1);
        Band {
            width,
            rows: first..first + n,
            data,
            scan: Scan::default(),
        }
    }

    pub fn rows(&self) -> Range<usize> {
        self.rows.clone()
    }

    /// Make every pixel white.
    pub fn clear(&mut self) {
        self.data.fill(255);
    }

    /// Fill `polys` (nonzero rule) with `rgb` at opacity `alpha`, through `clip`
    /// (coverage 0..=255 of each pixel of the band).
    pub fn fill(&mut self, polys: &Polys, rgb: [u8; 3], alpha: f32, clip: Option<&[u8]>) {
        let (w, first) = (self.width, self.rows.start);
        let alpha = alpha.clamp(0.0, 1.0);
        let data = &mut *self.data;
        let solid = [rgb[0], rgb[1], rgb[2], 255];
        let blend = |px: &mut [u8], a: f32| {
            for (v, c) in px.iter_mut().zip(rgb) {
                let d = *v as f32;
                *v = (d + (c as f32 - d) * a + 0.5) as u8;
            }
            if let Some(v) = px.get_mut(3) {
                *v = 255;
            }
        };
        self.scan
            .coverage(w, self.rows.clone(), polys, &mut |xs, y, c| {
                let a = c * alpha;
                let at = (y - first) * w;
                let (i, j) = (at + xs.start, at + xs.end);
                let Some(px) = data.get_mut(i * 4..j * 4) else {
                    return;
                };
                if let Some(m) = clip {
                    for (k, p) in px.chunks_exact_mut(4).enumerate() {
                        let a = a * (m.get(i + k).copied().unwrap_or(0) as f32 / 255.0);
                        if a > 0.0 {
                            blend(p, a);
                        }
                    }
                } else if a == 1.0 {
                    for p in px.chunks_exact_mut(4) {
                        p.copy_from_slice(&solid);
                    }
                } else if a > 0.0 {
                    for p in px.chunks_exact_mut(4) {
                        blend(p, a);
                    }
                }
            });
    }

    /// The coverage (0..=255) of `polys` on each pixel of the band, intersected with
    /// `prev`.
    pub fn mask(&mut self, polys: &Polys, prev: Option<&[u8]>) -> Vec<u8> {
        let (w, first) = (self.width, self.rows.start);
        let mut data = vec![0u8; w * self.rows.len()];
        self.scan
            .coverage(w, self.rows.clone(), polys, &mut |xs, y, c| {
                let at = (y - first) * w;
                if let Some(d) = data.get_mut(at + xs.start..at + xs.end) {
                    d.fill((c * 255.0 + 0.5) as u8);
                }
            });
        if let Some(p) = prev {
            for (d, q) in data.iter_mut().zip(p) {
                *d = ((*d as u16 * *q as u16) / 255) as u8;
            }
        }
        data
    }

    /// Draw `img` (RGB, `iw` x `ih`) through the pixel-to-image transform given by `at`:
    /// for each pixel in `x`, `y` it returns the image byte position, if any.
    pub fn image(
        &mut self,
        rgb: &[u8],
        xs: Range<usize>,
        ys: Range<usize>,
        at: impl Fn(usize, usize) -> Option<usize>,
        clip: Option<&[u8]>,
    ) {
        let ys = ys.start.max(self.rows.start)..ys.end.min(self.rows.end);
        for y in ys {
            for x in xs.clone() {
                let Some(si) = at(x, y) else { continue };
                let i = (y - self.rows.start) * self.width + x;
                let a = clip.map_or(1.0, |c| c.get(i).copied().unwrap_or(0) as f32 / 255.0);
                if let (Some(s), Some(d)) =
                    (rgb.get(si..si + 3), self.data.get_mut(i * 4..i * 4 + 4))
                {
                    for (d, s) in d.iter_mut().zip(s) {
                        *d = (*d as f32 + (*s as f32 - *d as f32) * a + 0.5) as u8;
                    }
                }
            }
        }
    }
}

/// A white picture to draw on as a whole.
pub struct Canvas {
    pub img: Image,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Canvas {
        Canvas {
            img: Image::new(width, height, [255, 255, 255, 255]),
        }
    }

    /// Fill `polys` (nonzero rule) with `rgb` at opacity `alpha`.
    pub fn fill(&mut self, polys: &Polys, rgb: [u8; 3], alpha: f32) {
        Band::new(self.img.width as usize, 0, &mut self.img.data).fill(polys, rgb, alpha, None);
    }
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
        c.fill(&[rect(2.0, 2.0, 5.5, 4.0)].into(), [0, 0, 0], 1.0);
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
            &[rect(-5.0, 1.0, 4.0, 3.0), rect(2.0, -3.0, 20.0, 2.0)].into(),
            [0, 0, 0],
            1.0,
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
            ]]
            .into(),
            [0, 0, 0],
            1.0,
        );
        c.fill(&[rect(-1e30, -1e30, 1e30, 1e30)].into(), [9, 9, 9], 1.0);
        assert_eq!(c.img.pixel(4, 4).map(|p| p[0]), Some(9));
    }
}
