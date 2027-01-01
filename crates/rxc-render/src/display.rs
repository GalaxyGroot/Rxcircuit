// SPDX-License-Identifier: MIT
//! The raster surface: it notes the drawing operations of a picture and then draws them,
//! band of rows by band of rows, on several threads. What lies outside the picture is
//! dropped when it is noted.

use crate::canvas::{Band, Polys, P};
use crate::png::Image;
use crate::raster::{tf, Surface};
use crate::stroke::{stroke, Join, StrokeStyle};
use rxc_geom::Matrix;
use rxc_model::Shared;
use std::ops::Range;
use std::sync::Mutex;

/// Rows per band.
const BAND: usize = 32;
/// Most threads used for one picture.
const MAX_THREADS: usize = 16;
/// Operations that are worth one more thread.
const OPS_PER_THREAD: usize = 64;

enum Kind {
    Fill {
        pts: Range<usize>,
        rgb: [u8; 3],
        alpha: f32,
    },
    Stroke {
        pts: Range<usize>,
        closed: bool,
        st: StrokeStyle,
        rgb: [u8; 3],
    },
    Image(Box<Picture>),
}

struct Picture {
    /// Pixels to image units.
    inv: Matrix,
    w: f32,
    h: f32,
    width: usize,
    rgb: Shared<Vec<u8>>,
    xs: Range<usize>,
}

struct Op {
    kind: Kind,
    /// The rows it may touch.
    rows: Range<usize>,
    /// Index in [`RasterSurface::clips`].
    clip: Option<usize>,
}

struct Clip {
    pts: Range<usize>,
    /// The clip this one is inside.
    outer: Option<usize>,
}

pub(crate) struct RasterSurface {
    w: u32,
    h: u32,
    pts: Vec<P>,
    ops: Vec<Op>,
    clips: Vec<Clip>,
    clip: Option<usize>,
    saved: Vec<Option<usize>>,
}

impl RasterSurface {
    pub(crate) fn new(w: u32, h: u32) -> RasterSurface {
        RasterSurface {
            w,
            h,
            pts: Vec::new(),
            ops: Vec::new(),
            clips: Vec::new(),
            clip: None,
            saved: Vec::new(),
        }
    }

    /// Keep `pts` and the rows they reach with `margin` around them; `None` outside the
    /// picture.
    fn note(&mut self, pts: &[P], margin: f32) -> Option<(Range<usize>, Range<usize>)> {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in pts {
            x0 = x0.min(p.x);
            x1 = x1.max(p.x);
            y0 = y0.min(p.y);
            y1 = y1.max(p.y);
        }
        let (w, h) = (self.w as f32, self.h as f32);
        let inside =
            x1 + margin >= 0.0 && x0 - margin <= w && y1 + margin >= 0.0 && y0 - margin <= h;
        if !inside {
            return None;
        }
        let rows = (y0 - margin).floor().max(0.0) as usize
            ..((y1 + margin).ceil().max(0.0) as usize).min(self.h as usize);
        let start = self.pts.len();
        self.pts.extend_from_slice(pts);
        (!rows.is_empty()).then_some((start..self.pts.len(), rows))
    }

    fn push(&mut self, kind: Kind, rows: Range<usize>) {
        self.ops.push(Op {
            kind,
            rows,
            clip: self.clip,
        });
    }

    /// Draw everything noted on a white picture.
    pub(crate) fn finish(self) -> Image {
        let mut img = Image {
            width: self.w,
            height: self.h,
            data: vec![0; self.w as usize * self.h as usize * 4],
        };
        self.finish_into(&mut img.data);
        img
    }

    /// [`Self::finish`] into the RGBA8 pixels `out`, whatever they hold.
    pub(crate) fn finish_into(self, out: &mut [u8]) {
        let w = self.w as usize;
        let mut bands: Vec<(Band, Vec<&Op>)> = out
            .chunks_mut((w * 4 * BAND).max(1))
            .enumerate()
            .map(|(i, d)| (Band::new(w, i * BAND, d), Vec::new()))
            .collect();
        for op in &self.ops {
            let last = op.rows.end.div_ceil(BAND).min(bands.len());
            for (_, ops) in bands
                .get_mut(op.rows.start / BAND..last)
                .unwrap_or_default()
            {
                ops.push(op);
            }
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = (1 + self.ops.len() / OPS_PER_THREAD)
            .min(cores)
            .min(MAX_THREADS);
        let queue = Mutex::new(bands.into_iter());
        let work = || loop {
            let next = match queue.lock() {
                Ok(mut q) => q.next(),
                Err(_) => None,
            };
            let Some((band, ops)) = next else { break };
            self.draw(band, &ops);
        };
        std::thread::scope(|s| {
            for _ in 1..threads {
                // without another thread this one does all
                let _ = std::thread::Builder::new().spawn_scoped(s, work);
            }
            work();
        });
    }

    fn draw(&self, mut band: Band, ops: &[&Op]) {
        band.clear();
        let mut polys = Polys::default();
        // masks of the clip in use and of those around it, outermost first
        let mut masks: Vec<(usize, Vec<u8>)> = Vec::new();
        let points = |r: &Range<usize>| self.pts.get(r.clone()).unwrap_or_default();
        for op in ops {
            if masks.last().map(|m| m.0) != op.clip {
                let mut chain = Vec::new();
                let mut c = op.clip;
                while let Some((i, clip)) = c.and_then(|i| Some((i, self.clips.get(i)?))) {
                    chain.push((i, clip));
                    c = clip.outer;
                }
                chain.reverse();
                let same = masks
                    .iter()
                    .zip(&chain)
                    .take_while(|(m, c)| m.0 == c.0)
                    .count();
                masks.truncate(same);
                for (i, clip) in chain.into_iter().skip(same) {
                    polys.clear();
                    polys.push(points(&clip.pts));
                    let m = band.mask(&polys, masks.last().map(|m| &*m.1));
                    masks.push((i, m));
                }
            }
            let mask = masks.last().map(|m| &*m.1);
            polys.clear();
            match &op.kind {
                Kind::Fill { pts, rgb, alpha } => {
                    polys.push(points(pts));
                    band.fill(&polys, *rgb, *alpha, mask);
                }
                Kind::Stroke {
                    pts,
                    closed,
                    st,
                    rgb,
                } => {
                    stroke(points(pts), *closed, st, &mut polys);
                    band.fill(&polys, *rgb, 1.0, mask);
                }
                Kind::Image(p) => {
                    let at = |x: usize, y: usize| {
                        let q = tf(&p.inv, x as f32 + 0.5, y as f32 + 0.5);
                        let ix = (q.x + p.w / 2.0).floor();
                        let iy = (p.h / 2.0 - q.y).floor();
                        (ix >= 0.0 && iy >= 0.0 && ix < p.w && iy < p.h)
                            .then(|| (iy as usize * p.width + ix as usize) * 3)
                    };
                    band.image(&p.rgb, p.xs.clone(), op.rows.clone(), at, mask);
                }
            }
        }
    }
}

impl Surface for RasterSurface {
    fn fill(&mut self, pts: &[P], rgb: [u8; 3], alpha: f32) {
        if let Some((pts, rows)) = self.note(pts, 1.0) {
            self.push(Kind::Fill { pts, rgb, alpha }, rows);
        }
    }

    fn stroke(&mut self, pts: &[P], closed: bool, st: &StrokeStyle, rgb: [u8; 3]) {
        // the farthest the stroker goes from the path: a miter, or a square cap's corner
        let reach = match st.join {
            Join::Miter => 5.0 * st.width,
            _ => st.width,
        };
        if let Some((pts, rows)) = self.note(pts, reach + 1.0) {
            let st = *st;
            self.push(
                Kind::Stroke {
                    pts,
                    closed,
                    st,
                    rgb,
                },
                rows,
            );
        }
    }

    fn clip(&mut self, pts: &[P]) {
        let start = self.pts.len();
        self.pts.extend_from_slice(pts);
        self.clips.push(Clip {
            pts: start..self.pts.len(),
            outer: self.clip,
        });
        self.clip = Some(self.clips.len() - 1);
    }

    fn save(&mut self) {
        self.saved.push(self.clip);
    }

    fn restore(&mut self) {
        if let Some(c) = self.saved.pop() {
            self.clip = c;
        }
    }

    fn image(&mut self, lm: &Matrix, img: &rxc_model::Image, _index: usize) {
        let (iw, ih) = (img.width as f32, img.height as f32);
        let corners = [
            tf(lm, -iw / 2.0, -ih / 2.0),
            tf(lm, iw / 2.0, -ih / 2.0),
            tf(lm, iw / 2.0, ih / 2.0),
            tf(lm, -iw / 2.0, ih / 2.0),
        ];
        let mut inv = *lm;
        inv.invert();
        let fx = |f: fn(f32, f32) -> f32, init: f32, sel: fn(&P) -> f32| {
            corners.iter().map(sel).fold(init, f)
        };
        let x0 = fx(f32::min, f32::MAX, |p| p.x).floor().max(0.0) as usize;
        let x1 = (fx(f32::max, f32::MIN, |p| p.x).ceil().max(0.0) as usize).min(self.w as usize);
        let y0 = fx(f32::min, f32::MAX, |p| p.y).floor().max(0.0) as usize;
        let y1 = (fx(f32::max, f32::MIN, |p| p.y).ceil().max(0.0) as usize).min(self.h as usize);
        if x0 < x1 && y0 < y1 {
            let p = Picture {
                inv,
                w: iw,
                h: ih,
                width: img.width as usize,
                rgb: img.rgb.clone(),
                xs: x0..x1,
            };
            self.push(Kind::Image(Box::new(p)), y0..y1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Canvas;
    use crate::stroke::Cap;

    /// A picture drawn in bands on threads is the one drawn at once.
    #[test]
    fn bands_join_without_a_seam() {
        let (w, h) = (150u32, 2 * BAND as u32 + 7);
        let mut s = RasterSurface::new(w, h);
        let mut c = Canvas::new(w, h);
        for i in 0..200 {
            let f = i as f32;
            let pts = [
                P::new(f * 1.7 - 30.0, (f * 7.3) % 90.0 - 10.0),
                P::new((f * 13.7) % 200.0 - 20.0, (f * 3.1) % 80.0),
                P::new((f * 5.9) % 170.0, 75.0 - f * 0.4),
            ];
            let rgb = [i as u8, 255 - i as u8, 60];
            let st = StrokeStyle {
                width: 0.3 + f / 40.0,
                cap: [Cap::Round, Cap::Square, Cap::Butt][i % 3],
                join: [Join::Miter, Join::Bevel][i % 2],
                dash: (i % 5 == 0).then_some([4.0, 3.0]),
            };
            s.stroke(&pts, i % 4 == 0, &st, rgb);
            let mut p = Polys::default();
            stroke(&pts, i % 4 == 0, &st, &mut p);
            c.fill(&p, rgb, 1.0);
            s.fill(&pts, rgb, 0.3);
            c.fill(&[pts.to_vec()].into(), rgb, 0.3);
        }
        assert!(s.finish() == c.img);
    }

    #[test]
    fn a_clip_ends_with_its_object() {
        let all = [
            P::new(0.0, 0.0),
            P::new(40.0, 0.0),
            P::new(40.0, 40.0),
            P::new(0.0, 40.0),
        ];
        let left = all.map(|p| P::new(p.x / 2.0, p.y));
        let top = all.map(|p| P::new(p.x, p.y / 2.0));
        let mut s = RasterSurface::new(40, 40);
        s.save();
        s.clip(&left);
        s.save();
        s.clip(&top);
        s.fill(&all, [1, 1, 1], 1.0);
        s.restore();
        s.fill(&[P::new(0.0, 30.0), all[2], all[3]], [2, 2, 2], 1.0);
        s.restore();
        s.fill(
            &[P::new(30.0, 30.0), P::new(40.0, 30.0), all[2]],
            [3, 3, 3],
            1.0,
        );
        let img = s.finish();
        let at = |x, y| img.pixel(x, y).map(|p| p[0]);
        assert_eq!(at(5, 5), Some(1));
        assert_eq!(at(25, 5), Some(255));
        assert_eq!(at(5, 25), Some(255));
        assert_eq!(at(5, 38), Some(2));
        assert_eq!(at(25, 39), Some(255));
        assert_eq!(at(38, 32), Some(3));
    }
}
