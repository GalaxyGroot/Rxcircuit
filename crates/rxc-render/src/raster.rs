// SPDX-License-Identifier: MIT
// Ported from xcircuit src/cairo.c (UDrawObject, xc_cairo_strokepath, UDrawPolygon,
// UDrawArc, UDrawPath, UDrawSpline, UDrawGraphic, xc_draw_glyph_object) and src/text.c
// (UDrawString0, UDrawCharString, UDrawChar).
//! Raster rendering of a page.
//!
//! The page is drawn as the C program draws it on screen (`UDrawObject` from the top
//! instance with the page wire width), into an RGBA8 image framed like the reference
//! images: the SVG export's view box (`-6 -6 width+6 height+6` in page units) fitted and
//! centered in the image ("xMidYMid meet").
//!
//! Text is drawn with XCircuit's vector fonts: every character is a glyph object of
//! `doc.fontlib`, stroked with width 2 (4 for derived bold fonts), slanted for derived
//! italic fonts, as `UDrawChar` does when no Cairo font is available.
//!
//! Differences from the screen rendering, as in the SVG and PostScript outputs: no pin
//! "X" marks, no bounding-box polygons (`BBOX` style), no grid or selection colors.
//! Stipples are drawn the way Cairo does: as the color with opacity (1 + stipple) / 8
//! (blended with white for `OPAQUE`).

use crate::canvas::{Canvas, Mask, P};
use crate::png::{Image, MAX_DIM};
use crate::stroke::{stroke, Cap, Join, StrokeStyle};
use crate::svg::{ctm_scale, flipadjust, glyph_height, line_lengths};
use rxc_geom::{to_short, Matrix, Point};
use rxc_model::params::{opsubstitute, resolve_string, ExprEval, ParamCtx};
use rxc_model::*;
use rxc_text::bbox::{pinadjust, toplevelheight, toplevelwidth};
use rxc_text::{glyph_metrics, ulength_parts};

/// Pixel margin of the view box (`PMARGIN` of svg.c).
const PMARGIN: f32 = 6.0;
/// Clip masks are drawn as well as applied (`areawin->showclipmasks` defaults to True).
const SHOW_CLIPMASKS: bool = true;
/// Nesting limit for glyph objects that contain instances.
const GLYPH_DEPTH: usize = 8;

/// Raster output options.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    /// Resolution used for the default image size (the page size the SVG export
    /// declares, in inches or cm, times `dpi`).
    pub dpi: f64,
    /// Image size in pixels, overriding the default; the drawing is fitted and centered.
    /// Sizes are limited to [`MAX_DIM`] (larger requests are scaled down, keeping the
    /// aspect ratio).
    pub size: Option<(u32, u32)>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            dpi: 100.0,
            size: None,
        }
    }
}

/// The default image size of page `page` at `dpi`: the SVG export's `width`/`height`
/// (`%.3g` inches or cm) times the resolution, rounded up. `None` if there is no page.
pub fn default_size(doc: &Doc, page: usize, dpi: f64) -> Option<(u32, u32)> {
    let pg = doc.pages.get(page)?;
    let pinst = pg.pageinst.as_ref()?;
    let cm = pg.coordstyle == CM;
    let cscale = pg.outscale as f64 * if cm { 0.35433071 } else { 0.375 };
    let div = if cm { 28.3464567 } else { 72.0 };
    let per_unit = if cm { dpi / 2.54 } else { dpi };
    let dim = |v: i32| -> u32 {
        let units = v as f64 * cscale / div;
        // the SVG writes %.3g
        let rounded = format!("{:.2e}", units)
            .parse::<f64>()
            .unwrap_or(units)
            .abs();
        let px = rounded * per_unit;
        if px.is_finite() {
            ((px - 1e-6).ceil().max(1.0)).min(u32::MAX as f64) as u32
        } else {
            1
        }
    };
    let dpi_ok = dpi.is_finite() && dpi > 0.0;
    if !dpi_ok {
        return None;
    }
    Some((dim(toplevelwidth(pinst).0), dim(toplevelheight(pinst).0)))
}

fn clamp_size(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1), h.max(1));
    let m = w.max(h);
    if m <= MAX_DIM {
        return (w, h);
    }
    let f = MAX_DIM as f64 / m as f64;
    (
        ((w as f64 * f).round() as u32).clamp(1, MAX_DIM),
        ((h as f64 * f).round() as u32).clamp(1, MAX_DIM),
    )
}

/// Render page `page` (0-based) into an RGBA8 image on a white background. Parameter
/// values are substituted into each object as it is drawn (as `svg_export` does, this
/// updates the document's elements). A missing page gives a 1x1 white image.
pub fn render_page_rgba(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    page: usize,
    opts: &RenderOptions,
) -> Image {
    if doc
        .pages
        .get(page)
        .and_then(|p| p.pageinst.as_ref())
        .is_none()
    {
        return Image::new(1, 1, [255, 255, 255, 255]);
    }
    let (w, h) = match opts.size {
        Some(s) => s,
        None => default_size(doc, page, opts.dpi).unwrap_or((1, 1)),
    };
    let (w, h) = clamp_size(w, h);
    let Some((ctm, pinst, wirewidth)) = page_frame(doc, page, w as f32, h as f32) else {
        return Image::new(1, 1, [255, 255, 255, 255]);
    };
    let mut r = Renderer {
        doc,
        out: RasterSurface {
            cv: Canvas::new(w, h),
            clip: None,
            saved: Vec::new(),
        },
        marks: None,
    };
    let mut top = pinst;
    r.object(&ctm, &mut top, 0, FOREGROUND, wirewidth, eval);
    r.out.cv.img
}

/// The user-to-pixel transform of an editor view (y down): `scale` pixels per user
/// unit, user point (`x0`, `y0`) at the lower-left corner of an image `height` pixels
/// high (the C `areawin->vscale` and `areawin->pcorner`).
pub fn view_matrix(scale: f32, x0: f32, y0: f32, height: f32) -> Matrix {
    Matrix {
        a: scale,
        b: 0.0,
        c: -scale * x0,
        d: 0.0,
        e: -scale,
        f: height + scale * y0,
    }
}

/// Render instance `inst` as the editor window draws its current object (`UDrawObject`
/// at the top level, so the instance's own position, scale and rotation are not
/// applied) into a `w` x `h` white image through the user-to-pixel transform `ctm`
/// (see [`view_matrix`]), with page wire width `wirewidth`. Sizes are clamped to
/// [`MAX_DIM`]; a non-finite or degenerate transform gives a blank image.
pub fn render_instance_view(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    inst: &Instance,
    wirewidth: f32,
    ctm: &Matrix,
    w: u32,
    h: u32,
) -> Image {
    render_instance_at_level(doc, eval, inst, wirewidth, ctm, w, h, 0, None)
}

/// The "x" the window draws where a pin or info label is attached; exports have none.
#[derive(Clone, Copy, Debug)]
pub struct PinMarks {
    /// Pixels per point of the screen.
    pub ppp: f32,
    /// Also mark the pins of the placed objects (`config pinpositions`, C `pinpointon`).
    pub placed: bool,
}

/// [`render_instance_view`] with the pins marked.
#[allow(clippy::too_many_arguments)]
pub fn render_editor_view(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    inst: &Instance,
    wirewidth: f32,
    ctm: &Matrix,
    w: u32,
    h: u32,
    marks: PinMarks,
) -> Image {
    render_instance_at_level(doc, eval, inst, wirewidth, ctm, w, h, 0, Some(marks))
}

/// [`render_instance_view`] with `inst` drawn as a placed instance (level 1), as library
/// pages and drawings show it: its position, scale and rotation apply, and pin and info
/// labels are hidden unless marked visible.
pub fn render_instance_as_placed(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    inst: &Instance,
    wirewidth: f32,
    ctm: &Matrix,
    w: u32,
    h: u32,
) -> Image {
    render_instance_at_level(doc, eval, inst, wirewidth, ctm, w, h, 1, None)
}

#[allow(clippy::too_many_arguments)]
fn render_instance_at_level(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    inst: &Instance,
    wirewidth: f32,
    ctm: &Matrix,
    w: u32,
    h: u32,
    level: usize,
    marks: Option<PinMarks>,
) -> Image {
    let (w, h) = (w.clamp(1, MAX_DIM), h.clamp(1, MAX_DIM));
    let finite = [ctm.a, ctm.b, ctm.c, ctm.d, ctm.e, ctm.f]
        .iter()
        .all(|v| v.is_finite());
    let det = ctm.a * ctm.e - ctm.b * ctm.d;
    let mut r = Renderer {
        doc,
        out: RasterSurface {
            cv: Canvas::new(w, h),
            clip: None,
            saved: Vec::new(),
        },
        marks,
    };
    if finite && det.abs() > 1e-12 {
        let ww = if wirewidth.is_finite() {
            wirewidth
        } else {
            1.0
        };
        let mut top = inst.clone();
        r.object(ctm, &mut top, level, FOREGROUND, ww, eval);
    }
    r.out.cv.img
}

/// The device transform of page `page` drawn into a `w` x `h` device area (y down): the
/// SVG view box fitted and centered. Returns the transform, the page instance and the page
/// wire width, or `None` without a page.
pub(crate) fn page_frame(
    doc: &Doc,
    page: usize,
    w: f32,
    h: f32,
) -> Option<(Matrix, Instance, f32)> {
    let pg = doc.pages.get(page)?;
    let pinst = pg.pageinst.clone()?;
    let bb = pinst.bbox;
    let vbw = bb.width as f32 + PMARGIN;
    let vbh = bb.height as f32 + PMARGIN;
    let s = (w / vbw).min(h / vbh);
    if !s.is_finite() || s <= 0.0 {
        return None;
    }
    let ox = (w - s * vbw) / 2.0;
    let oy = (h - s * vbh) / 2.0;
    let ctm = Matrix {
        a: s,
        b: 0.0,
        c: ox + s * (PMARGIN - bb.lowerleft.x as f32),
        d: 0.0,
        e: -s,
        f: oy + s * (PMARGIN + bb.lowerleft.y as f32 + bb.height as f32),
    };
    Some((ctm, pinst, pg.wirewidth))
}

/// Where the page renderer draws: the raster canvas or a PDF content stream. Points are
/// device coordinates (y down). A clip set by [`Surface::clip`] intersects the current one
/// and lasts until the matching [`Surface::restore`].
pub(crate) trait Surface {
    /// Fill polygons (nonzero rule) with a color at opacity `alpha`.
    fn fill(&mut self, polys: &[Vec<P>], rgb: [u8; 3], alpha: f32);
    /// Stroke a polyline.
    fn stroke(&mut self, pts: &[P], closed: bool, st: &StrokeStyle, rgb: [u8; 3]);
    /// Intersect the clip region with the polygons.
    fn clip(&mut self, polys: &[Vec<P>]);
    /// Save the clip region.
    fn save(&mut self);
    /// Restore the clip region saved last.
    fn restore(&mut self);
    /// Draw image `img` (top row first) on the unit-pixel square centered on the origin of
    /// `lm` (`UDrawGraphic`); `img.rgb` holds at least `width * height * 3` bytes.
    fn image(&mut self, lm: &Matrix, img: &rxc_model::Image, index: usize);
}

/// The raster surface: an anti-aliased canvas with an optional coverage clip.
struct RasterSurface {
    cv: Canvas,
    clip: Option<Mask>,
    saved: Vec<Option<Mask>>,
}

impl Surface for RasterSurface {
    fn fill(&mut self, polys: &[Vec<P>], rgb: [u8; 3], alpha: f32) {
        self.cv.fill(polys, rgb, alpha, self.clip.as_ref());
    }

    fn stroke(&mut self, pts: &[P], closed: bool, st: &StrokeStyle, rgb: [u8; 3]) {
        let mut polys = Vec::new();
        stroke(pts, closed, st, &mut polys);
        self.cv.fill(&polys, rgb, 1.0, self.clip.as_ref());
    }

    fn clip(&mut self, polys: &[Vec<P>]) {
        self.clip = Some(self.cv.mask(polys, self.clip.as_ref()));
    }

    fn save(&mut self) {
        self.saved.push(self.clip.clone());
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
        let (w, h) = (self.cv.width(), self.cv.height());
        let fx = |f: fn(f32, f32) -> f32, init: f32, sel: fn(&P) -> f32| {
            corners.iter().map(sel).fold(init, f)
        };
        let x0 = fx(f32::min, f32::MAX, |p| p.x).floor().max(0.0) as usize;
        let x1 = (fx(f32::max, f32::MIN, |p| p.x).ceil().max(0.0) as usize).min(w);
        let y0 = fx(f32::min, f32::MAX, |p| p.y).floor().max(0.0) as usize;
        let y1 = (fx(f32::max, f32::MIN, |p| p.y).ceil().max(0.0) as usize).min(h);
        for y in y0..y1 {
            for x in x0..x1 {
                let q = tf(&inv, x as f32 + 0.5, y as f32 + 0.5);
                let ix = (q.x + iw / 2.0).floor();
                let iy = (ih / 2.0 - q.y).floor();
                if ix < 0.0 || iy < 0.0 || ix >= iw || iy >= ih {
                    continue;
                }
                let si = (iy as usize * img.width as usize + ix as usize) * 3;
                let di = (y * w + x) * 4;
                let a = self
                    .clip
                    .as_ref()
                    .map(|c| c.data.get(y * w + x).copied().unwrap_or(0) as f32 / 255.0)
                    .unwrap_or(1.0);
                if let (Some(s), Some(d)) = (
                    img.rgb.get(si..si + 3),
                    self.cv.img.data.get_mut(di..di + 4),
                ) {
                    for k in 0..3 {
                        d[k] = (d[k] as f32 + (s[k] as f32 - d[k] as f32) * a + 0.5) as u8;
                    }
                }
            }
        }
    }
}

pub(crate) struct Renderer<'d, S: Surface> {
    pub(crate) doc: &'d mut Doc,
    pub(crate) out: S,
    pub(crate) marks: Option<PinMarks>,
}

pub(crate) fn tf(m: &Matrix, x: f32, y: f32) -> P {
    P::new(m.a * x + m.b * y + m.c, m.d * x + m.e * y + m.f)
}

fn tp(m: &Matrix, p: Point) -> P {
    tf(m, p.x as f32, p.y as f32)
}

/// Device points of a cubic Bezier (including both ends).
fn flatten_cubic(m: &Matrix, c: &[Point; 4], out: &mut Vec<P>, skip_first: bool) {
    let d = c.map(|p| tp(m, p));
    let l: f32 = d
        .windows(2)
        .map(|w| ((w[1].x - w[0].x).powi(2) + (w[1].y - w[0].y).powi(2)).sqrt())
        .sum();
    let n = if l.is_finite() {
        ((l / 3.0).ceil() as usize).clamp(8, 1024)
    } else {
        8
    };
    let start = usize::from(skip_first);
    for i in start..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let (b0, b1, b2, b3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push(P::new(
            b0 * d[0].x + b1 * d[1].x + b2 * d[2].x + b3 * d[3].x,
            b0 * d[0].y + b1 * d[1].y + b2 * d[2].y + b3 * d[3].y,
        ));
    }
}

/// Device points of an (elliptical) arc from `angle1` to `angle2`.
fn flatten_arc(m: &Matrix, a: &Arc) -> Vec<P> {
    let r = (a.radius as f32).abs();
    let ry = a.yaxis as f32;
    let (a1, a2) = (a.angle1, a.angle2);
    if !a1.is_finite() || !a2.is_finite() {
        return Vec::new();
    }
    let sweep = ((a2 - a1) as f64).to_radians();
    let rdev = (r.max(ry.abs()) * ctm_scale(m)).max(0.5) as f64;
    // chord error r * theta^2 / 8 <= 0.1 px
    let step = (0.8 / rdev).sqrt();
    let n = ((sweep.abs() / step).ceil() as usize).clamp(4, 2048);
    let (cx, cy) = (a.position.x as f64, a.position.y as f64);
    let mut pts: Vec<P> = (0..=n)
        .map(|i| {
            let t = (a1 as f64).to_radians() + sweep * i as f64 / n as f64;
            tf(
                m,
                (cx + r as f64 * t.cos()) as f32,
                (cy + ry as f64 * t.sin()) as f32,
            )
        })
        .collect();
    if a.radius < 0 {
        pts.reverse();
    }
    pts
}

impl<S: Surface> Renderer<'_, S> {
    fn rgb(&self, color: i32) -> [u8; 3] {
        let idx = if color == DEFAULTCOLOR {
            FOREGROUND
        } else {
            color
        };
        usize::try_from(idx)
            .ok()
            .and_then(|i| self.doc.colors.get(i))
            .map(|c| {
                [
                    (c.red >> 8) as u8,
                    (c.green >> 8) as u8,
                    (c.blue >> 8) as u8,
                ]
            })
            .unwrap_or([0, 0, 0])
    }

    /// `xc_cairo_strokepath`: fill and stroke one path given in device coordinates;
    /// `width` is the device line width.
    fn strokepath(&mut self, pts: &[P], style: u16, width: f32, color: i32) {
        if pts.is_empty() {
            return;
        }
        let rgb = self.rgb(color);
        let path = vec![pts.to_vec()];
        if style & CLIPMASK == 0 || SHOW_CLIPMASKS {
            if style & FILLED != 0 || style & OPAQUE != 0 {
                if style & FILLSOLID == FILLSOLID {
                    self.out.fill(&path, rgb, 1.0);
                } else if style & FILLED == 0 {
                    self.out.fill(&path, [255, 255, 255], 1.0);
                } else {
                    let m = (1 + ((style & FILLSOLID) >> 5)) as f32 / 8.0;
                    if style & OPAQUE != 0 {
                        let b = rgb.map(|c| (m * c as f32 + (1.0 - m) * 255.0 + 0.5) as u8);
                        self.out.fill(&path, b, 1.0);
                    } else {
                        self.out.fill(&path, rgb, m);
                    }
                }
            }
            if style & NOBORDER == 0 {
                let join = if style & SQUARECAP != 0 {
                    Join::Miter
                } else {
                    Join::Bevel
                };
                let (cap, dash) = if style & (DASHED | DOTTED) != 0 {
                    let on = if style & DOTTED != 0 {
                        width
                    } else {
                        4.0 * width
                    };
                    (Cap::Butt, Some([on, 4.0 * width]))
                } else if style & SQUARECAP != 0 {
                    (Cap::Square, None)
                } else {
                    (Cap::Round, None)
                };
                let st = StrokeStyle {
                    width,
                    cap,
                    join,
                    dash,
                };
                self.out.stroke(pts, style & UNCLOSED == 0, &st, rgb);
            }
        }
        if style & CLIPMASK != 0 {
            self.out.clip(&path);
        }
    }

    fn element(&mut self, m: &Matrix, kind: &Kind, color: i32, passwidth: f32, glyph: bool) {
        let sc = ctm_scale(m);
        match kind {
            Kind::Polygon(p) => {
                if !glyph && p.style & BBOX != 0 {
                    return;
                }
                let pts: Vec<P> = p.points.iter().map(|q| tp(m, *q)).collect();
                self.strokepath(&pts, p.style, p.width * passwidth * sc, color);
            }
            Kind::Arc(a) => {
                let pts = flatten_arc(m, a);
                self.strokepath(&pts, a.style, a.width * passwidth * sc, color);
            }
            Kind::Spline(s) => {
                let mut pts = Vec::new();
                flatten_cubic(m, &s.ctrl, &mut pts, false);
                self.strokepath(&pts, s.style, s.width * passwidth * sc, color);
            }
            Kind::Path(path) => {
                let mut pts: Vec<P> = Vec::new();
                let mut last: Option<Point> = None;
                for part in &path.parts {
                    match &part.kind {
                        Kind::Polygon(p) => {
                            let skip = usize::from(last.is_some());
                            pts.extend(p.points.iter().skip(skip).map(|q| tp(m, *q)));
                            if let Some(l) = p.points.last() {
                                last = Some(*l);
                            }
                        }
                        Kind::Spline(s) => {
                            if last != Some(s.ctrl[0]) {
                                pts.push(tp(m, s.ctrl[0]));
                            }
                            flatten_cubic(m, &s.ctrl, &mut pts, true);
                            last = Some(s.ctrl[3]);
                        }
                        _ => {}
                    }
                }
                self.strokepath(&pts, path.style, path.width * passwidth * sc, color);
            }
            Kind::Graphic(g) => self.graphic(m, g),
            _ => {}
        }
    }

    /// `UDrawGraphic`: the image centered on its position, top row up.
    fn graphic(&mut self, m: &Matrix, g: &Graphic) {
        let Some(img) = self.doc.images.get(g.image) else {
            return;
        };
        if img.width == 0
            || img.height == 0
            || img.rgb.len() < img.width as usize * img.height as usize * 3
        {
            return;
        }
        let mut lm = *m;
        lm.pre_mult(g.position, g.scale, g.rotation);
        let det = lm.a * lm.e - lm.b * lm.d;
        if det == 0.0 || !det.is_finite() {
            return;
        }
        self.out.image(&lm, img, g.image);
    }

    /// `UDrawObject`
    pub(crate) fn object(
        &mut self,
        ctm: &Matrix,
        inst: &mut Instance,
        level: usize,
        passcolor: i32,
        passwidth: f32,
        eval: &mut dyn ExprEval,
    ) {
        if level > HIERARCHY_LIMIT {
            return;
        }
        let mut lctm = *ctm;
        if level != 0 {
            lctm.pre_mult(inst.position, inst.scale, inst.rotation);
        }
        let mut passwidth = passwidth;
        if inst.style & LINE_INVARIANT != 0 && inst.scale != 0.0 {
            passwidth /= inst.scale.abs();
        }
        let obj = inst.thisobject;
        opsubstitute(self.doc, obj, Some(inst), eval);
        let Some(o) = self.doc.obj(obj) else { return };
        let parts = o.parts.clone();
        let objparams = o.params.clone();
        self.out.save();

        let defaultcolor = passcolor;
        let mut curcolor = passcolor;
        for e in &parts {
            if e.flags & DRAW_HIDE != 0 {
                continue;
            }
            if e.color != curcolor {
                curcolor = if e.color == DEFAULTCOLOR {
                    defaultcolor
                } else {
                    e.color
                };
            }
            match &e.kind {
                Kind::Instance(child) => {
                    let mut child = child.clone();
                    self.object(&lctm, &mut child, level + 1, curcolor, passwidth, eval);
                }
                Kind::Label(l) => {
                    if level == 0 || l.pin == 0 || l.anchor & PINVISIBLE != 0 {
                        let ctx = ParamCtx {
                            objparams: &objparams,
                            inst: Some(inst),
                        };
                        self.string(&lctm, l, curcolor, &ctx, eval);
                    }
                    if let Some(k) = self.marks.filter(|_| {
                        // the netlister's temporary labels start without a font
                        l.pin != 0 && matches!(l.string.first(), Some(StringPart::Font(_)))
                    }) {
                        let shown = l.anchor & PINVISIBLE != 0;
                        let placed = k.placed && (shown || (level == 1 && l.pin != INFO));
                        if level == 0 || placed {
                            self.pin_mark(&lctm, l.position, k.ppp, curcolor);
                        }
                    }
                }
                k => self.element(&lctm, k, curcolor, passwidth, false),
            }
        }
        self.out.restore();
    }

    /// `xc_draw_glyph_object`
    fn glyph(&mut self, m: &Matrix, gid: ObjId, color: i32, passwidth: f32, depth: usize) {
        if depth > GLYPH_DEPTH {
            return;
        }
        let Some(o) = self.doc.obj(gid) else { return };
        let parts = o.parts.clone();
        for e in &parts {
            match &e.kind {
                Kind::Instance(i) => {
                    let mut lm = *m;
                    lm.pre_mult(i.position, i.scale, i.rotation);
                    self.glyph(&lm, i.thisobject, color, passwidth, depth + 1);
                }
                Kind::Label(_) => {}
                k => self.element(m, k, color, passwidth, true),
            }
        }
    }

    /// `UDrawChar` + the loop of `UDrawCharString`: draw `text` at `offset`, advancing it.
    fn char_string(
        &mut self,
        m: &Matrix,
        text: &[u8],
        offset: &mut P,
        styles: u16,
        ffont: usize,
        group: i32,
        color: i32,
        tmpscale: f32,
    ) {
        let Some(font) = self.doc.fonts.get(ffont) else {
            return;
        };
        let fscale = font.scale;
        let fflags = font.flags;
        let encoding = font.encoding.clone();
        let tmpthick = if fflags & 0x21 == 0x21 { 4.0 } else { 2.0 };
        for &c in text {
            let p = Point::new(to_short(offset.x as f64), to_short(offset.y as f64));
            let mut cm = *m;
            cm.pre_mult(p, tmpscale, 0.0);
            let (adv, _, _) = glyph_metrics(self.doc, ffont, c);
            let localwidth = adv as f32 * fscale;
            if fflags & 0x22 == 0x22 {
                cm.slant(0.25);
            }
            if let Some(Some(gid)) = encoding.get(c as usize) {
                let mut gm = cm;
                gm.pre_mult(Point::new(0, 0), fscale, 0.0);
                self.glyph(&gm, *gid, color, tmpthick, 0);
            }
            if styles & 24 != 0 {
                let y = if styles & 8 != 0 {
                    -6.0
                } else {
                    group as f32 + 4.0
                };
                let pts = [tf(&cm, 0.0, y), tf(&cm, localwidth, y)];
                let st = StrokeStyle {
                    width: tmpthick * ctm_scale(&cm),
                    cap: Cap::Butt,
                    join: Join::Bevel,
                    dash: None,
                };
                let rgb = self.rgb(color);
                self.out.stroke(&pts, false, &st, rgb);
            }
            offset.x += localwidth * tmpscale;
        }
    }

    /// `UDrawXDown`: an "x", 6 points wide at any zoom.
    fn pin_mark(&mut self, m: &Matrix, at: Point, ppp: f32, color: i32) {
        let c = tf(m, f32::from(at.x), f32::from(at.y));
        let r = 3.0 * ppp;
        let st = StrokeStyle {
            width: ppp.max(1.0),
            cap: Cap::Butt,
            join: Join::Miter,
            dash: None,
        };
        let rgb = self.rgb(color);
        for d in [r, -r] {
            let pts = [P::new(c.x - r, c.y - d), P::new(c.x + r, c.y + d)];
            self.out.stroke(&pts, false, &st, rgb);
        }
    }

    /// `UDrawString0` (the pin's "x" is [`Self::pin_mark`]).
    fn string(
        &mut self,
        ctm: &Matrix,
        label: &Label,
        passcolor: i32,
        ctx: &ParamCtx<'_>,
        eval: &mut dyn ExprEval,
    ) {
        let fontcount = self.doc.fonts.len();
        if fontcount == 0 || !matches!(label.string.first(), Some(StringPart::Font(_))) {
            return;
        }
        let defaultcolor = passcolor;
        let mut curcolor = passcolor;
        let mut lctm = *ctm;
        lctm.pre_mult(label.position, label.scale, label.rotation);
        let tmpanchor = flipadjust(label.anchor, &mut lctm);

        let parts = resolve_string(&label.string, ctx, false, eval);
        let tmpext = ulength_parts(self.doc, &parts);
        let padding: Option<Vec<f32>> = line_lengths(self.doc, &parts)
            .map(|v| v.into_iter().map(|x| tmpext.maxwidth as f32 - x).collect());

        let mw = tmpext.maxwidth;
        let mut np = Point::new(
            (if tmpanchor & NOTLEFT != 0 {
                if tmpanchor & RIGHT != 0 {
                    -mw
                } else {
                    (-mw) >> 1
                }
            } else {
                0
            }) as i16,
            (if tmpanchor & NOTBOTTOM != 0 {
                if tmpanchor & TOP != 0 {
                    -(tmpext.ascent as i32)
                } else {
                    (-(tmpext.ascent as i32 + tmpext.base as i32)) >> 1
                }
            } else {
                -(tmpext.base as i32)
            }) as i16,
        );
        if label.pin != 0 {
            pinadjust(tmpanchor, &mut np, 1);
        }
        let mut newpoint = P::new(np.x as f32, np.y as f32);
        let oldx = newpoint.x;
        let mut baseline = newpoint.y;
        let mut linenum = 0usize;
        let pad = |x: f32, linenum: &mut usize| -> f32 {
            let Some(p) = &padding else { return x };
            let v = p.get(*linenum).copied().unwrap_or(0.0);
            *linenum += 1;
            if tmpanchor & JUSTIFYRIGHT != 0 {
                x + v
            } else if tmpanchor & TEXTCENTERED != 0 {
                (x as f64 + 0.5 * v as f64) as f32
            } else {
                x
            }
        };
        newpoint.x = pad(newpoint.x, &mut linenum);

        let mut fstyle: u16 = 0;
        let mut ffont: usize = 0;
        let mut oldfont: usize = 0;
        let mut oldstyle: u16 = 0;
        let mut tmpscale: f32 = 1.0;
        let mut natscale: f32 = 1.0;
        let mut group: i32 = 0;
        let mut tabstops: Vec<i16> = Vec::new();

        for (idx, part) in parts.iter().enumerate() {
            if !matches!(part, StringPart::Text(_)) {
                fstyle &= 0xfc7;
            }
            match part {
                StringPart::Font(f) => {
                    if *f >= 0 && (*f as usize) < fontcount {
                        ffont = *f as usize;
                        fstyle = 0;
                        if baseline == newpoint.y {
                            oldfont = ffont;
                            oldstyle = fstyle;
                        }
                    }
                }
                StringPart::Scale(s) => tmpscale = natscale * *s,
                StringPart::Kern(kx, ky) => {
                    newpoint.x += *kx as f32;
                    newpoint.y += *ky as f32;
                }
                StringPart::Color(c) => {
                    curcolor = if *c != DEFAULTCOLOR { *c } else { defaultcolor };
                }
                StringPart::TabBackward => {
                    if let Some(t) = tabstops.iter().rev().find(|t| (**t as f32) < newpoint.x) {
                        newpoint.x = *t as f32;
                    }
                }
                StringPart::TabForward => {
                    if let Some(t) = tabstops.iter().find(|t| (**t as f32) > newpoint.x) {
                        newpoint.x = *t as f32;
                    }
                }
                StringPart::TabStop => tabstops.push(to_short(newpoint.x as f64)),
                StringPart::Return(_) => {
                    tmpscale = 1.0;
                    natscale = 1.0;
                    baseline -= BASELINE as f32;
                    newpoint.y = baseline;
                    newpoint.x = pad(oldx, &mut linenum);
                }
                StringPart::Subscript => {
                    natscale = (natscale as f64 * rxc_text::SUBSCALE_D) as f32;
                    tmpscale = natscale;
                    newpoint.y -= to_short(((TEXTHEIGHT >> 1) as f32 * natscale) as f64) as f32;
                }
                StringPart::Superscript => {
                    natscale = (natscale as f64 * rxc_text::SUBSCALE_D) as f32;
                    tmpscale = natscale;
                    newpoint.y += to_short((TEXTHEIGHT as f32 * natscale) as f64) as f32;
                }
                StringPart::NormalScript => {
                    tmpscale = 1.0;
                    natscale = 1.0;
                    ffont = oldfont;
                    fstyle = oldstyle;
                    newpoint.y = baseline;
                }
                StringPart::Underline => fstyle |= 8,
                StringPart::Overline => {
                    if let Some(StringPart::Text(next)) = parts.get(idx + 1) {
                        group = 0;
                        for &c in next {
                            group = group.max(glyph_height(self.doc, ffont, c));
                        }
                        fstyle |= 16;
                    }
                }
                StringPart::HalfSpace | StringPart::QtrSpace => {
                    let fscale = self.doc.fonts.get(ffont).map(|f| f.scale).unwrap_or(1.0);
                    let (adv, _, _) = glyph_metrics(self.doc, ffont, b' ');
                    // UDrawChar returns the unscaled advance (stored in a short)
                    let addx = to_short((adv as f32 * fscale) as f64);
                    let sh = if matches!(part, StringPart::HalfSpace) {
                        1
                    } else {
                        2
                    };
                    newpoint.x += (addx >> sh) as f32;
                }
                StringPart::Text(t) => {
                    self.char_string(
                        &lctm,
                        t,
                        &mut newpoint,
                        fstyle,
                        ffont,
                        group,
                        curcolor,
                        tmpscale,
                    );
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_doc_and_missing_page() {
        let mut d = Doc::new();
        let img = render_page_rgba(
            &mut d,
            &mut rxc_model::params::NoEval,
            0,
            &RenderOptions {
                size: Some((20, 10)),
                ..RenderOptions::default()
            },
        );
        assert_eq!((img.width, img.height), (20, 10));
        assert!(img.data.iter().all(|&b| b == 255));
        let img = render_page_rgba(
            &mut d,
            &mut rxc_model::params::NoEval,
            99,
            &RenderOptions::default(),
        );
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(clamp_size(100_000, 10), (MAX_DIM, 1));
    }
}
