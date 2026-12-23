// SPDX-License-Identifier: MIT
//! The drawing window's view: user (drawing) coordinates to canvas coordinates.
//!
//! As in the C program (`areawin->vscale`, `areawin->pcorner`), a view is a scale and the
//! user point shown at the lower-left corner of the canvas; user y grows upwards, canvas
//! y downwards. Canvas coordinates are egui points relative to the canvas's top-left
//! corner; the renderer multiplies by the pixels-per-point factor.

/// Smallest and largest view scales (canvas points per user unit).
pub const MIN_SCALE: f64 = 1e-4;
pub const MAX_SCALE: f64 = 1e3;

/// A user-space rectangle: lower-left corner and size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct URect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl URect {
    pub fn union(&self, o: &URect) -> URect {
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = (self.x + self.w).max(o.x + o.w);
        let y1 = (self.y + self.h).max(o.y + o.h);
        URect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Canvas points per user unit.
    pub scale: f64,
    /// User coordinates of the canvas's lower-left corner.
    pub x0: f64,
    pub y0: f64,
}

/// `MINAUTOSCALE` (xcircuit.h): automatic fitting never zooms closer than this.
pub const MINAUTOSCALE: f64 = 0.75;
/// `DEFAULTGRIDSPACE` (xcircuit.h), the fitting margin in user units.
pub const DEFAULTGRIDSPACE: f64 = 32.0;

impl Default for View {
    fn default() -> Self {
        // the C default view (`viewscale` 0.5, `pcorner` (-32, -32))
        View {
            scale: 0.5,
            x0: -32.0,
            y0: -32.0,
        }
    }
}

fn finite(v: f64) -> bool {
    v.is_finite()
}

impl View {
    /// Canvas point (`px`, `py`) to user coordinates, on a canvas `height` points high.
    pub fn to_user(&self, px: f64, py: f64, height: f64) -> (f64, f64) {
        (
            px / self.scale + self.x0,
            (height - py) / self.scale + self.y0,
        )
    }

    /// User point to canvas coordinates.
    pub fn to_canvas(&self, ux: f64, uy: f64, height: f64) -> (f64, f64) {
        (
            (ux - self.x0) * self.scale,
            height - (uy - self.y0) * self.scale,
        )
    }

    /// The user rectangle shown on a `w` x `h` canvas.
    pub fn visible(&self, w: f64, h: f64) -> URect {
        URect {
            x: self.x0,
            y: self.y0,
            w: w / self.scale,
            h: h / self.scale,
        }
    }

    /// Zoom by `factor` keeping the user point under canvas point (`px`, `py`) fixed.
    pub fn zoom_about(&mut self, factor: f64, px: f64, py: f64, height: f64) {
        if !finite(factor) || factor <= 0.0 || !finite(px) || !finite(py) {
            return;
        }
        let (ux, uy) = self.to_user(px, py, height);
        let s = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        self.scale = s;
        self.x0 = ux - px / s;
        self.y0 = uy - (height - py) / s;
    }

    /// Move the view by (`dx`, `dy`) user units.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        if finite(dx) && finite(dy) {
            self.x0 += dx;
            self.y0 += dy;
        }
    }

    /// Put user point (`ux`, `uy`) at the center of a `w` x `h` canvas.
    pub fn center_on(&mut self, ux: f64, uy: f64, w: f64, h: f64) {
        if finite(ux) && finite(uy) {
            self.x0 = ux - w / 2.0 / self.scale;
            self.y0 = uy - h / 2.0 / self.scale;
        }
    }

    /// Fit rectangle `r` into a `w` x `h` canvas, centered.
    // Ported from xcircuit src/functions.c (centerview): a margin of DEFAULTGRIDSPACE on
    // each side, and never closer than MINAUTOSCALE (so an empty page keeps a usable zoom).
    pub fn fit(&mut self, r: &URect, w: f64, h: f64) {
        if !(finite(r.w) && finite(r.h) && finite(r.x) && finite(r.y) && w > 0.0 && h > 0.0) {
            return;
        }
        let (rw, rh) = (r.w.max(0.0), r.h.max(0.0));
        let fitw = w / (rw + 2.0 * DEFAULTGRIDSPACE);
        let fith = h / (rh + 2.0 * DEFAULTGRIDSPACE);
        let s = fitw.min(fith).min(MINAUTOSCALE).clamp(MIN_SCALE, MAX_SCALE);
        self.scale = s;
        self.center_on(r.x + rw / 2.0, r.y + rh / 2.0, w, h);
    }
}

/// A scrollbar's thumb along a track `len` points long: (start, length), for the view
/// span [`v0`, `v0 + vlen`] within the extent [`e0`, `e0 + elen`] (both in user units).
pub fn thumb(e0: f64, elen: f64, v0: f64, vlen: f64, len: f64) -> (f64, f64) {
    if !(elen > 0.0 && finite(elen) && finite(v0) && finite(vlen)) {
        return (0.0, len);
    }
    let start = ((v0 - e0) / elen * len).clamp(0.0, len);
    let l = (vlen / elen * len).clamp(8.0_f64.min(len), len);
    (start.min(len - l), l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn round_trip_and_orientation() {
        let v = View {
            scale: 0.25,
            x0: -100.0,
            y0: 40.0,
        };
        let h = 600.0;
        // the lower-left canvas corner is (x0, y0)
        assert!(close(v.to_user(0.0, h, h), (-100.0, 40.0)));
        // canvas y down = user y up
        let (_, a) = v.to_user(10.0, 100.0, h);
        let (_, b) = v.to_user(10.0, 200.0, h);
        assert!(a > b);
        for &(x, y) in &[(0.0, 0.0), (123.5, -77.0), (-5000.0, 9000.0)] {
            let (px, py) = v.to_canvas(x, y, h);
            assert!(close(v.to_user(px, py, h), (x, y)));
        }
        // one user unit is `scale` canvas points
        let (p0, _) = v.to_canvas(0.0, 0.0, h);
        let (p1, _) = v.to_canvas(4.0, 0.0, h);
        assert!((p1 - p0 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut v = View::default();
        let h = 400.0;
        let before = v.to_user(130.0, 70.0, h);
        v.zoom_about(1.5, 130.0, 70.0, h);
        assert!((v.scale - 0.75).abs() < 1e-12);
        assert!(close(v.to_user(130.0, 70.0, h), before));
        v.zoom_about(f64::NAN, 1.0, 1.0, h);
        v.zoom_about(0.0, 1.0, 1.0, h);
        assert!((v.scale - 0.75).abs() < 1e-12);
        for _ in 0..100 {
            v.zoom_about(10.0, 0.0, 0.0, h);
        }
        assert_eq!(v.scale, MAX_SCALE);
    }

    #[test]
    fn fit_empty_or_small_drawing_keeps_a_usable_zoom() {
        // an empty page (zero-size box) used to zoom to MAX_SCALE: nothing could be drawn
        let mut v = View::default();
        let empty = URect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        };
        v.fit(&empty, 800.0, 600.0);
        assert!((v.scale - MINAUTOSCALE).abs() < 1e-12);
        let c = v.to_canvas(0.0, 0.0, 600.0);
        assert!(close(c, (400.0, 300.0)), "origin centered: {c:?}");
        // a tall library column fits its height
        let col = URect {
            x: 24.0,
            y: -9054.0,
            w: 277.0,
            h: 8983.0,
        };
        v.fit(&col, 800.0, 600.0);
        assert!((v.scale - 600.0 / (8983.0 + 64.0)).abs() < 1e-12);
    }

    #[test]
    fn fit_centers_the_box() {
        let mut v = View::default();
        let r = URect {
            x: 100.0,
            y: -50.0,
            w: 800.0,
            h: 200.0,
        };
        v.fit(&r, 400.0, 300.0);
        // centerview: min(400 / (800 + 64), 300 / (200 + 64), MINAUTOSCALE)
        assert!((v.scale - 400.0 / 864.0).abs() < 1e-12);
        let c = v.to_canvas(500.0, 50.0, 300.0);
        assert!(close(c, (200.0, 150.0)));
        let vis = v.visible(400.0, 300.0);
        assert!(vis.x < r.x && vis.x + vis.w > r.x + r.w);
        // degenerate input leaves the view alone
        let before = v;
        v.fit(&r, 0.0, 300.0);
        assert_eq!(v, before);
    }

    #[test]
    fn scroll_thumbs() {
        assert_eq!(thumb(0.0, 100.0, 0.0, 100.0, 200.0), (0.0, 200.0));
        assert_eq!(thumb(0.0, 100.0, 50.0, 25.0, 200.0), (100.0, 50.0));
        // a tiny view keeps a grabbable thumb inside the track
        let (s, l) = thumb(0.0, 1e9, 1e9, 1.0, 200.0);
        assert_eq!(l, 8.0);
        assert!(s + l <= 200.0);
        assert_eq!(thumb(0.0, 0.0, 0.0, 1.0, 50.0), (0.0, 50.0));
    }
}
