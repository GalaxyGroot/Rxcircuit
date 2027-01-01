// SPDX-License-Identifier: MIT
//! rxc-geom (L0): points, transformation matrices, arcs, Bezier splines and bounding boxes,
//! with XCircuit's exact arithmetic (C `float` vs `double` promotion, `short` truncation),
//! so coordinates computed here match the C program bit for bit.
//!
//! Ported from xcircuit src/functions.c (calcarc, calcspline, computecoeffs, initsplines,
//! U*CTM, UTransformbyCTM, UTransformPoints, InvTransformPoints, bboxcalc).

/// XCircuit's angle conversion factor (`RADFAC`, pi / 180), a C `double` constant.
pub const RADFAC: f64 = 0.0174532925199;
/// Number of points in a full-circle arc approximation (`RSTEPS`).
pub const RSTEPS: i32 = 72;
/// Points per spline approximation (`SPLINESEGS`).
pub const SPLINESEGS: usize = 20;
/// Interior spline points (`INTSEGS`).
pub const INTSEGS: usize = SPLINESEGS - 2;
/// Maximum number of arc points (`RSTEPS + 1`).
pub const ARC_MAX_POINTS: usize = RSTEPS as usize + 1;

/// Integer point, as XCircuit's `XPoint` (C `short` coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i16,
    pub y: i16,
}

impl Point {
    pub const fn new(x: i16, y: i16) -> Point {
        Point { x, y }
    }
}

/// Floating point, as XCircuit's `XfPoint` (C `float`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FPoint {
    pub x: f32,
    pub y: f32,
}

/// Bounding box: lower-left corner plus width and height (C `Dimension`, unsigned short).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BBox {
    pub lowerleft: Point,
    pub width: u16,
    pub height: u16,
}

/// C conversion of a float/double to `short` (truncation toward zero, then wrap to 16 bits
/// as the C compilers used for the reference do for in-range `int` values).
#[inline]
pub fn to_short(v: f64) -> i16 {
    if !v.is_finite() {
        return 0;
    }
    let t = v.trunc();
    // C: (short)(double) is undefined out of int range; clamp to int, then wrap like (short)int.
    let i = if t >= i32::MAX as f64 {
        i32::MAX
    } else if t <= i32::MIN as f64 {
        i32::MIN
    } else {
        t as i32
    };
    i as i16
}

/// C `(int)` conversion of a double (truncate, saturating instead of undefined behavior).
#[inline]
pub fn to_int(v: f64) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let t = v.trunc();
    if t >= i32::MAX as f64 {
        i32::MAX
    } else if t <= i32::MIN as f64 {
        i32::MIN
    } else {
        t as i32
    }
}

/// Round half away from zero to `short`, as `(fx >= 0) ? (short)(fx + 0.5) : (short)(fx - 0.5)`.
#[inline]
pub fn round_short(fx: f32) -> i16 {
    let d = fx as f64;
    if fx >= 0.0 {
        to_short(d + 0.5)
    } else {
        to_short(d - 0.5)
    }
}

/// 2-D affine matrix as XCircuit's `Matrix`:
/// `x' = a*x + b*y + c`, `y' = d*x + e*y + f` (all C `float`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Default for Matrix {
    fn default() -> Self {
        Matrix::identity()
    }
}

impl Matrix {
    /// `UResetCTM`
    pub const fn identity() -> Matrix {
        Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 0.0,
            e: 1.0,
            f: 0.0,
        }
    }

    /// `UMultCTM`: post-multiply by a placement (position, scale, rotation in degrees).
    /// A negative scale flips in x only.
    pub fn mult(&mut self, position: Point, scale: f32, rotate: f32) {
        let drot = rotate as f64 * RADFAC;
        let yscale = if scale < 0.0 { -scale } else { scale };
        let tmpa = (scale as f64 * drot.cos()) as f32;
        let tmpb = (yscale as f64 * drot.sin()) as f32;
        let tmpd = (-(scale as f64) * drot.sin()) as f32;
        let tmpe = (yscale as f64 * drot.cos()) as f32;

        let mata = self.a * tmpa + self.d * tmpb;
        let matb = self.b * tmpa + self.e * tmpb;
        let matc = self.c * tmpa + self.f * tmpb + position.x as f32;

        self.d = self.d * tmpe + self.a * tmpd;
        self.e = self.e * tmpe + self.b * tmpd;
        self.f = self.f * tmpe + self.c * tmpd + position.y as f32;

        self.a = mata;
        self.b = matb;
        self.c = matc;
    }

    /// `UPreMultCTM`: pre-multiply by a placement.
    pub fn pre_mult(&mut self, position: Point, scale: f32, rotate: f32) {
        let drot = rotate as f64 * RADFAC;
        let yscale = if scale < 0.0 { -scale } else { scale };
        let tmpa = (scale as f64 * drot.cos()) as f32;
        let tmpb = (yscale as f64 * drot.sin()) as f32;
        let tmpd = (-(scale as f64) * drot.sin()) as f32;
        let tmpe = (yscale as f64 * drot.cos()) as f32;

        self.c += self.a * position.x as f32 + self.b * position.y as f32;
        self.f += self.d * position.x as f32 + self.e * position.y as f32;

        let mata = self.a * tmpa + self.b * tmpd;
        self.b = self.a * tmpb + self.b * tmpe;
        let matd = self.d * tmpa + self.e * tmpd;
        self.e = self.d * tmpb + self.e * tmpe;
        self.a = mata;
        self.d = matd;
    }

    /// `UPreMultCTMbyMat`
    pub fn pre_mult_mat(&mut self, pre: &Matrix) {
        let mata = pre.a * self.a + pre.d * self.b;
        self.c += pre.c * self.a + pre.f * self.b;
        self.b = pre.b * self.a + pre.e * self.b;
        self.a = mata;
        let matd = pre.a * self.d + pre.d * self.e;
        self.f += pre.c * self.d + pre.f * self.e;
        self.e = pre.b * self.d + pre.e * self.e;
        self.d = matd;
    }

    /// `USlantCTM`: x' = x + beta * y
    pub fn slant(&mut self, beta: f32) {
        self.b += self.a * beta;
        self.e += self.d * beta;
    }

    /// `InvertCTM`. A singular matrix is left unchanged (C would divide by zero).
    pub fn invert(&mut self) {
        let det = self.a * self.e - self.b * self.d;
        if det == 0.0 || !det.is_finite() {
            return;
        }
        let tx = self.b * self.f - self.c * self.e;
        let ty = self.d * self.c - self.a * self.f;
        let tmpa = self.a;
        self.b = -self.b / det;
        self.d = -self.d / det;
        self.a = self.e / det;
        self.e = tmpa / det;
        self.c = tx / det;
        self.f = ty / det;
    }

    /// `UGetCTMRotation`
    pub fn rotation(&self) -> f32 {
        let rad = (self.d as f64).atan2(self.a as f64);
        (rad / RADFAC) as f32
    }

    /// `UGetCTMScale`
    pub fn scale(&self) -> f32 {
        ((self.a as f64) * (self.a as f64) + (self.d as f64) * (self.d as f64)).sqrt() as f32
    }

    /// `UTransformbyCTM` for one point.
    pub fn transform(&self, p: Point) -> Point {
        let fx = self.a * p.x as f32 + self.b * p.y as f32 + self.c;
        let fy = self.d * p.x as f32 + self.e * p.y as f32 + self.f;
        Point {
            x: round_short(fx),
            y: round_short(fy),
        }
    }

    /// `UfTransformbyCTM` for one point.
    pub fn transform_f(&self, p: FPoint) -> Point {
        let fx = self.a * p.x + self.b * p.y + self.c;
        let fy = self.d * p.x + self.e * p.y + self.f;
        Point {
            x: round_short(fx),
            y: round_short(fy),
        }
    }

    /// `UTransformbyCTM`
    pub fn transform_all(&self, pts: &[Point]) -> Vec<Point> {
        pts.iter().map(|p| self.transform(*p)).collect()
    }
}

/// `UTransformPoints`: place points by position, scale and rotation.
pub fn transform_points(points: &[Point], atpt: Point, scale: f32, rotate: f32) -> Vec<Point> {
    let mut m = Matrix::identity();
    m.mult(atpt, scale, rotate);
    m.transform_all(points)
}

/// [`transform_points`] of a fixed number of points.
pub fn transform_array<const N: usize>(
    points: [Point; N],
    atpt: Point,
    scale: f32,
    rotate: f32,
) -> [Point; N] {
    let mut m = Matrix::identity();
    m.mult(atpt, scale, rotate);
    points.map(|p| m.transform(p))
}

/// `InvTransformPoints`: transform points inward to the next hierarchical level.
pub fn inv_transform_points(points: &[Point], atpt: Point, scale: f32, rotate: f32) -> Vec<Point> {
    let mut m = Matrix::identity();
    m.pre_mult(atpt, scale, rotate);
    m.invert();
    m.transform_all(points)
}

/// The arc point count `calcarc` uses for the given angles.
pub fn arc_point_count(angle1: f32, angle2: f32) -> usize {
    // sarc = (int)(angle2 - angle1) * RSTEPS
    let sarc = to_int((angle2 - angle1) as f64).saturating_mul(RSTEPS);
    let mut number = sarc / 360 + 1;
    if sarc % 360 != 0 {
        number += 1;
    }
    number.clamp(1, ARC_MAX_POINTS as i32) as usize
}

/// `calcarc`: the polyline approximation of an arc. `radius` is negative for a reversed arc.
pub fn calc_arc(position: Point, radius: i16, yaxis: i16, angle1: f32, angle2: f32) -> Vec<FPoint> {
    let number = arc_point_count(angle1, angle2);
    let steps = if number > 1 { number as f32 - 1.0 } else { 1.0 };
    let delta = (RADFAC * (((angle2 - angle1) / steps) as f64)) as f32;
    let mut theta = (angle1 as f64 * RADFAC) as f32;
    let rabs = (radius as f32).abs() as f64;
    let mut pts = Vec::with_capacity(number);
    for _ in 0..number - 1 {
        pts.push(FPoint {
            x: (position.x as f32 as f64 + rabs * (theta as f64).cos()) as f32,
            y: (position.y as f32 as f64 + yaxis as f32 as f64 * (theta as f64).sin()) as f32,
        });
        theta += delta;
    }
    let theta = (angle2 as f64 * RADFAC) as f32;
    pts.push(FPoint {
        x: (position.x as f32 as f64 + rabs * (theta as f64).cos()) as f32,
        y: (position.y as f32 as f64 + yaxis as f32 as f64 * (theta as f64).sin()) as f32,
    });
    if radius < 0 {
        pts.reverse();
    }
    pts
}

/// Spline parameter tables (`initsplines`): t, t², t³ for the interior points.
pub struct SplineTables {
    pub par: [f32; INTSEGS],
    pub parsq: [f32; INTSEGS],
    pub parcb: [f32; INTSEGS],
}

/// `initsplines`
pub fn spline_tables() -> SplineTables {
    let mut t = SplineTables {
        par: [0.0; INTSEGS],
        parsq: [0.0; INTSEGS],
        parcb: [0.0; INTSEGS],
    };
    for idx in 0..INTSEGS {
        let v = (idx as f32 + 1.0) / (INTSEGS as f32 + 1.0);
        t.par[idx] = v;
        t.parsq[idx] = v * v;
        t.parcb[idx] = t.parsq[idx] * v;
    }
    t
}

/// `computecoeffs`: (ax, bx, cx, ay, by, cy)
pub fn spline_coeffs(ctrl: &[Point; 4]) -> (f32, f32, f32, f32, f32, f32) {
    let cx = (3.0f64 * (ctrl[1].x as i32 - ctrl[0].x as i32) as f32 as f64) as f32;
    let bx = (3.0f64 * (ctrl[2].x as i32 - ctrl[1].x as i32) as f32 as f64 - cx as f64) as f32;
    let ax = (ctrl[3].x as i32 - ctrl[0].x as i32) as f32 - cx - bx;
    let cy = (3.0f64 * (ctrl[1].y as i32 - ctrl[0].y as i32) as f32 as f64) as f32;
    let by = (3.0f64 * (ctrl[2].y as i32 - ctrl[1].y as i32) as f32 as f64 - cy as f64) as f32;
    let ay = (ctrl[3].y as i32 - ctrl[0].y as i32) as f32 - cy - by;
    (ax, bx, cx, ay, by, cy)
}

/// `calcspline`: the interior points of a cubic Bezier.
pub fn calc_spline(ctrl: &[Point; 4]) -> [FPoint; INTSEGS] {
    let t = spline_tables();
    let (ax, bx, cx, ay, by, cy) = spline_coeffs(ctrl);
    let mut out = [FPoint::default(); INTSEGS];
    for (idx, o) in out.iter_mut().enumerate() {
        o.x = ax * t.parcb[idx] + bx * t.parsq[idx] + cx * t.par[idx] + ctrl[0].x as f32;
        o.y = ay * t.parcb[idx] + by * t.parsq[idx] + cy * t.par[idx] + ctrl[0].y as f32;
    }
    out
}

/// Running extents as XCircuit's `bboxcalc` (llx, lly, urx, ury as C `short`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extents {
    pub llx: i16,
    pub lly: i16,
    pub urx: i16,
    pub ury: i16,
}

impl Extents {
    /// Empty extents as XCircuit initializes them (llx = lly = 32767, urx = ury = -32768).
    pub const fn empty() -> Extents {
        Extents {
            llx: i16::MAX,
            lly: i16::MAX,
            urx: i16::MIN,
            ury: i16::MIN,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.llx > self.urx || self.lly > self.ury
    }

    /// `bboxcalc` on x and y.
    pub fn add(&mut self, p: Point) {
        if p.x < self.llx {
            self.llx = p.x;
        }
        if p.x > self.urx {
            self.urx = p.x;
        }
        if p.y < self.lly {
            self.lly = p.y;
        }
        if p.y > self.ury {
            self.ury = p.y;
        }
    }

    pub fn add_all(&mut self, pts: &[Point]) {
        for p in pts {
            self.add(*p);
        }
    }

    /// As a `BBox` (width/height wrap to C `Dimension`).
    pub fn to_bbox(&self) -> BBox {
        BBox {
            lowerleft: Point::new(self.llx, self.lly),
            width: (self.urx as i32 - self.llx as i32) as u16,
            height: (self.ury as i32 - self.lly as i32) as u16,
        }
    }
}

/// Corner points of a bbox, in XCircuit's order (ll, ul, ur, lr).
pub fn bbox_corners(b: &BBox) -> [Point; 4] {
    let llx = b.lowerleft.x;
    let lly = b.lowerleft.y;
    let urx = (llx as i32 + b.width as i32) as i16;
    let ury = (lly as i32 + b.height as i32) as i16;
    [
        Point::new(llx, lly),
        Point::new(llx, ury),
        Point::new(urx, ury),
        Point::new(urx, lly),
    ]
}

/// `sqwirelen`
pub fn sq_wire_len(a: Point, b: Point) -> i64 {
    let dx = b.x as i64 - a.x as i64;
    let dy = b.y as i64 - a.y as i64;
    dx * dx + dy * dy
}

/// `finddist`: squared distance from point `u` to the segment `p1`-`p2`.
pub fn find_dist(p1: Point, p2: Point, u: Point) -> i64 {
    let c = sq_wire_len(p1, p2);
    let a = sq_wire_len(p1, u);
    let b = sq_wire_len(p2, u);
    let frac = a - b;
    if frac >= c {
        b
    } else if -frac >= c {
        a
    } else {
        let protod = (c + a - b) as f32;
        let den = (c << 2) as f32;
        if den == 0.0 {
            return a;
        }
        a - ((protod * protod) / den) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_transform() {
        let m = Matrix::identity();
        assert_eq!(m.transform(Point::new(3, -4)), Point::new(3, -4));
    }

    #[test]
    fn rotate_90() {
        let p = transform_points(&[Point::new(10, 0)], Point::new(0, 0), 1.0, 90.0);
        // XCircuit rotation is clockwise in user space: (10,0) -> (0,-10)
        assert_eq!(p[0], Point::new(0, -10));
    }

    #[test]
    fn flip_x() {
        let p = transform_points(&[Point::new(10, 5)], Point::new(1, 1), -1.0, 0.0);
        assert_eq!(p[0], Point::new(-9, 6));
    }

    #[test]
    fn inverse_roundtrip() {
        let pts = [Point::new(17, -23), Point::new(-100, 64)];
        let at = Point::new(32, -16);
        let out = transform_points(&pts, at, 2.0, 270.0);
        let back = inv_transform_points(&out, at, 2.0, 270.0);
        assert_eq!(back.as_slice(), &pts);
    }

    #[test]
    fn full_circle_points() {
        assert_eq!(arc_point_count(0.0, 360.0), 73);
        assert_eq!(arc_point_count(0.0, 90.0), 19);
        assert_eq!(arc_point_count(0.0, 45.5), 10);
        assert_eq!(arc_point_count(10.0, 10.0), 1);
        let pts = calc_arc(Point::new(0, 0), 10, 10, 0.0, 360.0);
        assert_eq!(pts.len(), 73);
        assert!((pts[0].x - 10.0).abs() < 1e-5);
        assert!((pts[18].y - 10.0).abs() < 1e-4);
    }

    #[test]
    fn reversed_arc() {
        let f = calc_arc(Point::new(0, 0), 10, 10, 0.0, 90.0);
        let r = calc_arc(Point::new(0, 0), -10, 10, 0.0, 90.0);
        assert_eq!(f.first(), r.last());
    }

    #[test]
    fn spline_straight_line() {
        let ctrl = [
            Point::new(0, 0),
            Point::new(10, 0),
            Point::new(20, 0),
            Point::new(30, 0),
        ];
        let pts = calc_spline(&ctrl);
        for (i, p) in pts.iter().enumerate() {
            let t = (i as f32 + 1.0) / 19.0;
            assert!((p.x - 30.0 * t).abs() < 1e-3);
            assert_eq!(p.y, 0.0);
        }
    }

    #[test]
    fn extents() {
        let mut e = Extents::empty();
        assert!(e.is_empty());
        e.add_all(&[Point::new(-5, 3), Point::new(7, -2)]);
        let b = e.to_bbox();
        assert_eq!(b.lowerleft, Point::new(-5, -2));
        assert_eq!((b.width, b.height), (12, 5));
    }

    #[test]
    fn short_conversion() {
        assert_eq!(round_short(2.5), 3);
        assert_eq!(round_short(-2.5), -3);
        assert_eq!(round_short(f32::NAN), 0);
        assert_eq!(to_short(1e30), -1); // (short)INT_MAX
    }
}
