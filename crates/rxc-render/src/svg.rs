// SPDX-License-Identifier: MIT
// Ported from xcircuit src/svg.c (svg_printcolor, svg_blendcolor, svg_stroke,
// svg_strokepath, SVGDrawGraphic, SVGDrawSpline, SVGDrawPolygon, SVGDrawArc, SVGDrawPath,
// SVGDrawObject, SVGDrawString, OutputSVG) and src/functions.c (UTopScale, UTopTransScale,
// UTopRotation, flipadjust, UPreScaleCTM, pinadjust).
//! SVG export of a page, as `xcircuit::svg <file>` writes it.
//!
//! The C code keeps the transformation in a global stack (`UPushCTM`/`UPopCTM`); here each
//! drawing routine gets the current matrix by value and works on a copy. Parameter values
//! are substituted into each object as it is drawn (`psubstitute`), which, as in C,
//! updates the object's elements in the document.

use rxc_geom::{to_int, to_short, Matrix, Point, RADFAC};
use rxc_model::cfmt::{fmt_f, fmt_g, fmt_g_prec};
use rxc_model::params::{opsubstitute, resolve_string, ExprEval, ParamCtx};
use rxc_model::*;
use rxc_text::bbox::{pinadjust, toplevelheight, toplevelwidth};
use rxc_text::{glyph_metrics, ulength_parts, SUBSCALE_D};

/// Pixel margin around the drawing (`PMARGIN`).
const PMARGIN: i32 = 6;
/// `EPS` of functions.c.
const EPS: f64 = 1e-9;
/// `IN_CM_CONVERT`
const IN_CM_CONVERT: f64 = 28.3464567;
/// `INCHSCALE` and `CMSCALE` as the C `double` constants.
const INCHSCALE_D: f64 = 0.375;
const CMSCALE_D: f64 = 0.35433071;

/// Symbol font characters from 32 as HTML (`symbol_html_encoding`; only 32..157 are used).
const SYMBOL_HTML: [&str; 157] = [
    " ", "!", "&#8704;", "#", "&#8707;", "%", "&", "?", "(", ")", "*", "+", ",", "&#8722;", ".",
    "/", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", ":", ";", "&lt;", "=", "&gt;", "?",
    "&#8773;", "&#913;", "&#914;", "&#935;", "&#916;", "&#917;", "&#934;", "&#915;", "&#919;",
    "&#921;", "&#977;", "&#922;", "&#923;", "&#924;", "&#925;", "&#927;", "&#928;", "&#920;",
    "&#929;", "&#931;", "&#932;", "&#933;", "&#963;", "&#937;", "&#926;", "&#936;", "&#918;", "[",
    "&#8756;", "]", "&#8869;", "_", "&#8254;", "&#945;", "&#946;", "&#967;", "&#948;", "&#949;",
    "&#966;", "&#947;", "&#951;", "&#953;", "&#966;", "&#954;", "&#955;", "&#956;", "&#957;",
    "&#959;", "&#960;", "&#952;", "&#961;", "&#963;", "&#964;", "&#965;", "&#969;", "&#969;",
    "&#958;", "&#968;", "&#950;", "{", "|", "}", "~", "", "", "", "", "", "", "", "", "", "", "",
    "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "",
    "&#978;", "&#8242;", "&#8804;", "&#8260;", "&#8734;", "&#402;", "&#9827;", "&#9830;",
    "&#9829;", "&#9824;", "&#8596;", "&#8592;", "&#8593;", "&#8594;", "&#8595;", "&#176;",
    "&#177;", "&#8243;", "&#8805;", "&#215;", "&#8733;", "&#8706;", "&#8226;", "&#247;", "&#8800;",
    "&#8801;", "&#8773;", "&#8230;",
];

/// Standard encoding, characters 161..252, as HTML code points (`standard_html_encoding`).
const STANDARD_HTML: [u32; 92] = [
    161, 162, 163, 8725, 165, 131, 167, 164, 146, 147, 171, 8249, 8250, 64256, 64258, 0, 8211,
    8224, 8225, 183, 0, 182, 8226, 8218, 8222, 8221, 187, 8230, 8240, 0, 191, 0, 96, 180, 710, 126,
    713, 728, 729, 168, 0, 730, 184, 0, 733, 731, 711, 8212, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 508, 0, 170, 0, 0, 0, 0, 321, 216, 338, 186, 0, 0, 0, 0, 0, 230, 0, 0, 0, 185, 0,
    0, 322, 248, 339, 223,
];

/// `UGetCTMScale` (float arithmetic, double square root).
pub(crate) fn ctm_scale(m: &Matrix) -> f32 {
    ((m.a * m.a + m.d * m.d) as f64).sqrt() as f32
}

/// `UTopTransScale`
fn trans_scale(m: &Matrix, length: f32) -> f32 {
    length * ctm_scale(m)
}

/// `UGetCTMRotation`
fn ctm_rotation(m: &Matrix) -> f32 {
    let rads = (m.d as f64).atan2(m.a as f64) as f32;
    (rads as f64 / RADFAC) as f32
}

/// The `if` condition shared by `UPreScaleCTM` and `flipadjust` (negative x scale).
fn x_flipped(m: &Matrix) -> bool {
    let a = m.a as f64;
    a < -EPS || (a < EPS && a > -EPS && (m.d * m.b) < 0.0)
}

/// `UPreScaleCTM`
fn pre_scale(m: &mut Matrix) {
    if x_flipped(m) {
        m.a = -m.a;
        m.d = -m.d;
    }
    if m.e as f64 > EPS {
        m.e = -m.e;
        m.b = -m.b;
    }
}

/// `flipadjust`: anchoring (and CTM) adjusted for flip invariance.
pub(crate) fn flipadjust(anchor: u16, m: &mut Matrix) -> u16 {
    let mut tmp = anchor & !FLIPINV;
    if anchor & FLIPINV != 0 {
        if x_flipped(m) && (tmp & (RIGHT | NOTLEFT)) != NOTLEFT {
            tmp ^= RIGHT | NOTLEFT;
        }
        if m.e as f64 > EPS && (tmp & (TOP | NOTBOTTOM)) != NOTBOTTOM {
            tmp ^= TOP | NOTBOTTOM;
        }
        pre_scale(m);
    }
    tmp
}

/// C `printf("%<w>g")`
fn fmt_wg(v: f64, w: usize) -> String {
    format!("{:>w$}", fmt_g(v), w = w)
}

/// Advance of a glyph as svg.c computes it: `(short)((llx + width) * scale)`.
fn glyph_advance(doc: &Doc, font: usize, c: u8) -> i16 {
    let scale = doc.fonts.get(font).map(|f| f.scale).unwrap_or(1.0);
    let (adv, _, _) = glyph_metrics(doc, font, c);
    to_short(((adv as i32) as f32 * scale) as f64)
}

/// Glyph height scaled by the font scale: `(int)((float)bbox.height * scale)`.
pub(crate) fn glyph_height(doc: &Doc, font: usize, c: u8) -> i32 {
    let Some(f) = doc.fonts.get(font) else {
        return 0;
    };
    let Some(Some(gid)) = f.encoding.get(c as usize) else {
        return 0;
    };
    let Some(g) = doc.obj(*gid) else { return 0 };
    to_int((g.bbox.height as f32 * f.scale) as f64)
}

/// The line lengths (`xtotal` at each line end) that `ULength` records into
/// `tlinfo->padding`; `None` if the string has a single line (padding stays NULL).
/// Same arithmetic as `rxc_text::ulength_parts`.
pub(crate) fn line_lengths(doc: &Doc, parts: &[StringPart]) -> Option<Vec<f32>> {
    if !parts.iter().any(|p| matches!(p, StringPart::Return(_))) {
        return None;
    }
    let mut lines = Vec::new();
    let mut natscale: f32 = 1.0;
    let oldscale: f32 = 1.0;
    let mut strscale: f32 = 1.0;
    let mut locscale: f32 = 1.0;
    let mut xtotal: f32 = 0.5;
    let mut ykern: f32 = 0.0;
    let mut font: Option<usize> = None;
    let mut tabstops: Vec<i16> = Vec::new();
    for p in parts {
        match p {
            StringPart::Superscript => {
                natscale = (natscale as f64 * SUBSCALE_D) as f32;
                strscale = natscale;
                ykern += TEXTHEIGHT as f32 * natscale;
            }
            StringPart::Subscript => {
                natscale = (natscale as f64 * SUBSCALE_D) as f32;
                strscale = natscale;
                ykern = (ykern as f64 - (TEXTHEIGHT as f32 * natscale) as f64 / 2.0) as f32;
            }
            StringPart::NormalScript => {
                natscale = oldscale;
                strscale = oldscale;
                ykern = 0.0;
            }
            StringPart::Return(_) => {
                lines.push(xtotal);
                natscale = oldscale;
                strscale = oldscale;
                ykern = 0.0;
                xtotal = 0.5;
            }
            StringPart::HalfSpace | StringPart::QtrSpace => {
                if let Some(f) = font {
                    let (adv, _, _) = glyph_metrics(doc, f, b' ');
                    let div = if matches!(p, StringPart::HalfSpace) {
                        2.0
                    } else {
                        4.0
                    };
                    xtotal = (xtotal as f64 + adv * locscale as f64 * strscale as f64 / div) as f32;
                }
            }
            StringPart::TabBackward => {
                if let Some(t) = tabstops.iter().rev().find(|t| (**t as f32) < xtotal) {
                    xtotal = *t as f32;
                }
            }
            StringPart::TabForward => {
                if let Some(t) = tabstops.iter().find(|t| (**t as f32) > xtotal) {
                    xtotal = *t as f32;
                }
            }
            StringPart::TabStop => tabstops.push(to_short(xtotal as f64)),
            StringPart::Scale(s) => strscale = natscale * *s,
            StringPart::Kern(kx, ky) => {
                xtotal += *kx as f32;
                ykern += *ky as f32;
            }
            StringPart::Font(f) => {
                if *f >= 0 && (*f as usize) < doc.fonts.len() {
                    font = Some(*f as usize);
                    locscale = doc.fonts.get(*f as usize).map(|x| x.scale).unwrap_or(1.0);
                    if ykern == 0.0 {
                        natscale = locscale;
                    }
                }
            }
            StringPart::Text(t) => {
                let Some(f) = font else { continue };
                for &c in t {
                    let (adv, _, _) = glyph_metrics(doc, f, c);
                    xtotal += adv as f32 * locscale * strscale;
                }
            }
            _ => {}
        }
    }
    lines.push(xtotal);
    Some(lines)
}

/// `short += float` / `short += double` as C does it.
fn add_pad(x: i16, pad: f32, centered: bool) -> i16 {
    if centered {
        to_short(x as f64 + 0.5 * pad as f64)
    } else {
        to_short((x as f32 + pad) as f64)
    }
}

struct Svg<'d> {
    doc: &'d mut Doc,
    out: Vec<u8>,
    wirewidth: f32,
}

impl Svg<'_> {
    fn s(&mut self, t: &str) {
        self.out.extend_from_slice(t.as_bytes());
    }

    /// `svg_printcolor`
    fn printcolor(&mut self, passcolor: i32, prefix: &str) {
        if passcolor == DEFAULTCOLOR || passcolor < 0 {
            return;
        }
        let Some(c) = self.doc.colors.get(passcolor as usize).copied() else {
            return;
        };
        let t = format!(
            "{prefix}\"#{:02x}{:02x}{:02x}\" ",
            c.red >> 8,
            c.green >> 8,
            c.blue >> 8
        );
        self.s(&t);
    }

    /// `svg_blendcolor`. The C code looks the color up by pixel value although it is
    /// given a color index (and then uses uninitialized values if there is no match);
    /// here the index is used when no pixel matches.
    fn blendcolor(&mut self, passcolor: i32, prefix: &str, amount: i32) {
        let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
        if passcolor != DEFAULTCOLOR {
            let c = self
                .doc
                .colors
                .iter()
                .find(|c| c.pixel == passcolor)
                .or_else(|| {
                    usize::try_from(passcolor)
                        .ok()
                        .and_then(|i| self.doc.colors.get(i))
                });
            if let Some(c) = c {
                r = (c.red >> 8) as i32;
                g = (c.green >> 8) as i32;
                b = (c.blue >> 8) as i32;
            }
        }
        let bl = |v: i32| ((v * amount) + (255 * (8 - amount))) >> 3;
        let t = format!("{prefix}\"#{:02x}{:02x}{:02x}\" ", bl(r), bl(g), bl(b));
        self.s(&t);
    }

    /// `svg_stroke`
    fn stroke(&mut self, ctm: &Matrix, passcolor: i32, style: u16, width: f32) {
        let tmpwidth = trans_scale(ctm, self.wirewidth * width);
        let minwidth = (to_short(tmpwidth as f64) as i32).max(1);

        if style & FILLED != 0 || style & OPAQUE != 0 {
            if style & FILLSOLID == FILLSOLID {
                self.printcolor(passcolor, "fill=");
            } else if style & FILLED == 0 {
                self.s("fill=\"white\" ");
            } else {
                let shade = 1 + ((style & FILLSOLID) >> 5) as i32;
                if style & OPAQUE != 0 {
                    self.blendcolor(passcolor, "fill=", shade);
                } else {
                    self.printcolor(passcolor, "fill=");
                    let t = format!("fill-opacity=\"{}\" ", fmt_g((shade as f32 / 8.0) as f64));
                    self.s(&t);
                }
            }
        } else {
            self.s("fill=\"none\" ");
        }

        if style & NOBORDER == 0 {
            let w = fmt_g(tmpwidth as f64);
            if style & (DASHED | DOTTED) != 0 {
                let solidpart = if style & DASHED != 0 {
                    4 * minwidth
                } else {
                    minwidth
                };
                let t = format!(
                    "style=\"stroke-dasharray:{},{}\" ",
                    solidpart as i16,
                    (4 * minwidth) as i16
                );
                self.s(&t);
                self.s(&format!("stroke-width=\"{w}\" "));
                self.s("stroke-linecap=\"butt\" ");
                if style & SQUARECAP != 0 {
                    self.s("stroke-linejoin=\"miter\" ");
                } else {
                    self.s("stroke-linejoin=\"bevel\" ");
                }
            } else {
                self.s(&format!("stroke-width=\"{w}\" "));
                if style & SQUARECAP != 0 {
                    self.s("stroke-linejoin=\"miter\" ");
                    self.s("stroke-linecap=\"projecting\" ");
                } else {
                    self.s("stroke-linejoin=\"bevel\" ");
                    self.s("stroke-linecap=\"round\" ");
                }
            }
            self.printcolor(passcolor, "stroke=");
        } else {
            self.s("stroke=\"none\" ");
        }
        self.s("/>\n");
    }

    /// `svg_strokepath`
    fn strokepath(&mut self, ctm: &Matrix, passcolor: i32, style: u16, width: f32) {
        if style & UNCLOSED == 0 {
            self.s("z\" ");
        } else {
            self.s("\" ");
        }
        self.stroke(ctm, passcolor, style, width);
    }

    /// `SVGDrawGraphic`
    fn graphic(&mut self, ctm: &Matrix, g: &Graphic) {
        let Some(img) = self.doc.images.get(g.image) else {
            return;
        };
        let width = img.width as i32;
        let height = img.height as i32;
        let mut outname = img.filename.clone();
        match outname.rfind('.') {
            Some(i) => {
                outname.truncate(i);
                outname.push_str(".png");
            }
            None => outname.push_str(".png"),
        }
        let mut lctm = *ctm;
        lctm.pre_mult(g.position, g.scale, g.rotation);
        let corner = Point::new(-(width >> 1) as i16, (height >> 1) as i16);
        let ppt = lctm.transform(corner);
        let tscale = g.scale * ctm_scale(ctm);
        let mut rotation = g.rotation + ctm_rotation(ctm);
        if rotation >= 360.0 {
            rotation -= 360.0;
        } else if rotation < 0.0 {
            rotation += 360.0;
        }
        let t = format!(
            "<image transform=\"translate({},{}) scale({}) rotate({})\"\n  width=\"{}px\" height=\"{}px\" xlink:href=\"{}\">\n</image>\n",
            ppt.x,
            ppt.y,
            fmt_g(tscale as f64),
            fmt_f(rotation as f64, 6),
            width,
            height,
            outname
        );
        self.s(&t);
    }

    /// `SVGDrawSpline`
    fn spline(&mut self, ctm: &Matrix, sp: &Spline, passcolor: i32) {
        let [p0, p1, p2, p3] = sp.ctrl.map(|q| ctm.transform(q));
        let t = format!(
            "<path d=\"M{},{} C{},{} {},{} {},{} ",
            p0.x, p0.y, p1.x, p1.y, p2.x, p2.y, p3.x, p3.y
        );
        self.s(&t);
        self.strokepath(ctm, passcolor, sp.style, sp.width);
    }

    /// `SVGDrawPolygon`
    fn polygon(&mut self, ctm: &Matrix, poly: &Polygon, passcolor: i32) {
        let pts = ctm.transform_all(&poly.points);
        let Some(first) = pts.first() else { return };
        self.s("<path ");
        if poly.style & BBOX != 0 {
            self.s("visibility=\"hidden\" ");
        }
        let mut t = format!("d=\"M{},{} L", first.x, first.y);
        for p in pts.iter().skip(1) {
            t.push_str(&format!("{},{} ", p.x, p.y));
        }
        self.s(&t);
        self.strokepath(ctm, passcolor, poly.style, poly.width);
    }

    /// `SVGDrawArc`
    fn arc(&mut self, ctm: &Matrix, a: &Arc, passcolor: i32) {
        let r0 = to_int(trans_scale(ctm, a.radius as f32) as f64);
        let r1 = to_int(trans_scale(ctm, a.yaxis as f32) as f64);
        let tarc = to_int((a.angle2 - a.angle1) as f64);
        if tarc == 360 {
            let c = ctm.transform(a.position);
            let t = format!(
                "<ellipse cx=\"{}\" cy=\"{}\" rx=\"{}\" ry=\"{}\" ",
                c.x, c.y, r0, r1
            );
            self.s(&t);
            self.stroke(ctm, passcolor, a.style, a.width);
        } else {
            let (Some(f), Some(l)) = (a.points.first(), a.points.last()) else {
                return;
            };
            let e0 = ctm.transform_f(*f);
            let e1 = ctm.transform_f(*l);
            let t = format!(
                "<path d=\"M{},{} A{},{} 0 {},{} {},{} ",
                e0.x,
                e0.y,
                r0,
                r1,
                i32::from(tarc > 180),
                i32::from(ctm.a * ctm.e >= 0.0),
                e1.x,
                e1.y
            );
            self.s(&t);
            self.strokepath(ctm, passcolor, a.style, a.width);
        }
    }

    /// `SVGDrawPath`
    fn path(&mut self, ctm: &Matrix, path: &Path, passcolor: i32) {
        let mut t = String::from("<path d=\"");
        let mut firstpt = true;
        for part in &path.parts {
            match &part.kind {
                Kind::Polygon(p) => {
                    let pts = ctm.transform_all(&p.points);
                    if firstpt {
                        if let Some(f) = pts.first() {
                            t.push_str(&format!("M{},{} ", f.x, f.y));
                        }
                        firstpt = false;
                    }
                    t.push('L');
                    for q in pts.iter().skip(1) {
                        t.push_str(&format!("{},{} ", q.x, q.y));
                    }
                }
                Kind::Spline(s) => {
                    let [p0, p1, p2, p3] = s.ctrl.map(|q| ctm.transform(q));
                    if firstpt {
                        t.push_str(&format!("M{},{} ", p0.x, p0.y));
                        firstpt = false;
                    }
                    t.push_str(&format!(
                        "C{},{} {},{} {},{} ",
                        p1.x, p1.y, p2.x, p2.y, p3.x, p3.y
                    ));
                }
                _ => {}
            }
        }
        self.s(&t);
        self.strokepath(ctm, passcolor, path.style, path.width);
    }

    /// `SVGDrawObject`
    fn object(
        &mut self,
        ctm: &Matrix,
        inst: &mut Instance,
        level: usize,
        passcolor: i32,
        eval: &mut dyn ExprEval,
    ) {
        if level > HIERARCHY_LIMIT {
            return;
        }
        let mut lctm = *ctm;
        if level != 0 {
            lctm.pre_mult(inst.position, inst.scale, inst.rotation);
        }
        let obj = inst.thisobject;
        opsubstitute(self.doc, obj, Some(inst), eval);
        let Some(o) = self.doc.obj(obj) else { return };
        let parts = o.parts.clone();
        let objparams = o.params.clone();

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
                Kind::Polygon(p) => {
                    if level == 0 || p.style & BBOX == 0 {
                        self.polygon(&lctm, p, curcolor);
                    }
                }
                Kind::Spline(s) => self.spline(&lctm, s, curcolor),
                Kind::Arc(a) => self.arc(&lctm, a, curcolor),
                Kind::Path(p) => self.path(&lctm, p, curcolor),
                Kind::Graphic(g) => self.graphic(&lctm, g),
                Kind::Instance(child) => {
                    let mut child = child.clone();
                    self.object(&lctm, &mut child, level + 1, curcolor, eval);
                }
                Kind::Label(l) => {
                    if level == 0 || l.pin == 0 || l.anchor & PINVISIBLE != 0 {
                        let ctx = ParamCtx {
                            objparams: &objparams,
                            inst: Some(inst),
                        };
                        self.string(&lctm, l, curcolor, &ctx, eval);
                    }
                }
            }
        }
    }

    /// `SVGDrawString`
    fn string(
        &mut self,
        ctm: &Matrix,
        label: &Label,
        passcolor: i32,
        ctx: &ParamCtx<'_>,
        eval: &mut dyn ExprEval,
    ) {
        let fontcount = self.doc.fonts.len();
        if fontcount == 0 {
            return;
        }
        if !matches!(label.string.first(), Some(StringPart::Font(_))) {
            return;
        }
        let mut lctm = *ctm;
        lctm.pre_mult(label.position, label.scale, label.rotation);
        let tmpanchor = flipadjust(label.anchor, &mut lctm);

        let t = format!(
            "<g transform=\"matrix({} {} {} {} {} {})\" ",
            fmt_wg(lctm.a as f64, 4),
            fmt_wg(lctm.d as f64, 4),
            fmt_wg(-lctm.b as f64, 4),
            fmt_wg(-lctm.e as f64, 4),
            fmt_wg(lctm.c as f64, 3),
            fmt_wg(lctm.f as f64, 3)
        );
        self.s(&t);
        self.printcolor(passcolor, "fill=");
        self.s(">\n");

        let parts = resolve_string(&label.string, ctx, false, eval);
        let doc: &Doc = self.doc;
        let tmpext = ulength_parts(doc, &parts);
        let padding: Option<Vec<f32>> = line_lengths(doc, &parts)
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
        let oldx = np.x;
        let mut baseline = np.y;

        let mut out = String::new();
        let mut raw: Vec<u8> = Vec::new();
        let mut open_text: i32 = -1;
        let mut open_span: i32 = 0;
        let mut open_decor: i32 = 0;
        let mut decorations: Vec<(i16, i16)> = Vec::new();
        let mut group: i16 = 0;
        let mut linenum = 0usize;
        let mut ffont: usize = 0;
        let mut oldfont: usize = 0;
        let mut olinerise: i32 = 4;
        let mut tmpscale: f32;
        let mut natscale: f32 = 1.0;
        let mut tabstops: Vec<i16> = Vec::new();

        let apply_pad = |x: i16, linenum: &mut usize| -> i16 {
            let Some(pad) = &padding else { return x };
            let p = pad.get(*linenum).copied().unwrap_or(0.0);
            *linenum += 1;
            if tmpanchor & JUSTIFYRIGHT != 0 {
                add_pad(x, p, false)
            } else if tmpanchor & TEXTCENTERED != 0 {
                add_pad(x, p, true)
            } else {
                x
            }
        };
        np.x = apply_pad(np.x, &mut linenum);

        let family = |f: usize| doc.fonts.get(f).map(|x| x.family.as_str()).unwrap_or("");
        let flags = |f: usize| doc.fonts.get(f).map(|x| x.flags).unwrap_or(0);

        for (idx, part) in parts.iter().enumerate() {
            // Close spans as the C code does before handling each part.
            match part {
                StringPart::Return(_) | StringPart::Scale(_) | StringPart::Font(_) => {
                    while open_span > 0 {
                        out.push_str("</tspan>");
                        open_span -= 1;
                    }
                    while open_text > 0 {
                        out.push_str("</tspan>");
                        open_text -= 1;
                    }
                    if open_decor != 0 {
                        decorations.push((np.x, -group));
                        open_decor -= 1;
                    }
                }
                StringPart::Kern(..)
                | StringPart::TabForward
                | StringPart::TabBackward
                | StringPart::TabStop
                | StringPart::HalfSpace
                | StringPart::QtrSpace
                | StringPart::NoLine
                | StringPart::Underline
                | StringPart::Overline
                | StringPart::Subscript
                | StringPart::Superscript
                | StringPart::NormalScript => {
                    while open_span > 1 {
                        out.push_str("</tspan>");
                        open_span -= 1;
                    }
                    if open_decor != 0 {
                        decorations.push((np.x, -group));
                        open_decor -= 1;
                    }
                }
                _ => {}
            }

            match part {
                StringPart::Font(_) | StringPart::Scale(_) => {
                    // FONT_SCALE reads the union's `font` member: the float's bits.
                    let fnum: i64 = match part {
                        StringPart::Font(f) => *f as i64,
                        StringPart::Scale(s) => s.to_bits() as i32 as i64,
                        _ => -1,
                    };
                    if fnum >= 0 && (fnum as usize) < fontcount {
                        ffont = fnum as usize;
                        if baseline == np.y {
                            oldfont = ffont;
                        }
                    }
                    out.push_str(if open_text < 0 {
                        "<text stroke=\"none\" "
                    } else {
                        "<tspan stroke=\"none\" "
                    });
                    out.push_str("font-family=");
                    let fam = family(ffont);
                    if fam == "Symbol" || fam.starts_with("Times") {
                        out.push_str("\"Times\" ");
                    } else {
                        out.push_str(&format!("\"{fam}\" "));
                    }
                    let fl = flags(ffont);
                    if fl & 0x1 != 0 {
                        out.push_str(" font-weight=\"bold\" ");
                    }
                    if fl & 0x2 != 0 {
                        if fam == "Helvetica" {
                            out.push_str(" font-style=\"oblique\" ");
                        } else {
                            out.push_str(" font-style=\"italic\" ");
                        }
                    }
                    olinerise = if fam == "Helvetica" { 7 } else { 4 };
                    if let StringPart::Scale(s) = part {
                        tmpscale = natscale * *s;
                        if baseline == np.y {
                            natscale = tmpscale;
                        }
                    } else {
                        tmpscale = 1.0;
                    }
                    out.push_str(&format!(
                        "font-size=\"{}\" >",
                        fmt_g((tmpscale * 40.0) as f64)
                    ));
                    out.push_str(&format!("<tspan x=\"{}\" y=\"{}\">", np.x, -(np.y as i32)));
                    open_text += 1;
                    open_span += 1;
                }
                StringPart::Kern(kx, ky) => {
                    np.x = np.x.wrapping_add(*kx);
                    np.y = np.y.wrapping_add(*ky);
                    out.push_str(&format!("<tspan dx=\"{kx}\" dy=\"{ky}\">"));
                    open_text += 1;
                }
                StringPart::TabBackward => {
                    if let Some(t) = tabstops.iter().rev().find(|t| **t < np.x) {
                        np.x = *t;
                    }
                    out.push_str(&format!("<tspan x=\"{}\">", np.x));
                    open_span += 1;
                }
                StringPart::TabForward => {
                    if let Some(t) = tabstops.iter().find(|t| **t > np.x) {
                        np.x = *t;
                    }
                    out.push_str(&format!("<tspan x=\"{}\">", np.x));
                    open_span += 1;
                }
                StringPart::TabStop => {
                    tabstops.push(np.x);
                    out.push_str(&format!("<tspan x=\"{}\">", np.x));
                    open_span += 1;
                }
                StringPart::Return(_) => {
                    natscale = 1.0;
                    baseline = (baseline as i32 - BASELINE) as i16;
                    np.y = baseline;
                    np.x = apply_pad(oldx, &mut linenum);
                    out.push_str(&format!("<tspan x=\"{}\" y=\"{}\">", np.x, -(np.y as i32)));
                    open_span += 1;
                }
                StringPart::Subscript => {
                    natscale = (natscale as f64 * SUBSCALE_D) as f32;
                    let deltay = to_short(((TEXTHEIGHT >> 1) as f32 * natscale) as f64);
                    np.y = np.y.wrapping_sub(deltay);
                    out.push_str(&format!(
                        "<tspan dy=\"{}\" font-size=\"{}\">",
                        deltay,
                        fmt_g((40.0 * natscale) as f64)
                    ));
                    open_span += 1;
                }
                StringPart::Superscript => {
                    natscale = (natscale as f64 * SUBSCALE_D) as f32;
                    let deltay = to_short((TEXTHEIGHT as f32 * natscale) as f64);
                    np.y = np.y.wrapping_add(deltay);
                    out.push_str(&format!(
                        "<tspan dy=\"{}\" font-size=\"{}\">",
                        -(deltay as i32),
                        fmt_g((40.0 * natscale) as f64)
                    ));
                    open_span += 1;
                }
                StringPart::NormalScript => {
                    natscale = 1.0;
                    ffont = oldfont;
                    np.y = baseline;
                    // (The C code writes the baseline without inverting it.)
                    out.push_str(&format!("<tspan y=\"{baseline}\">"));
                    open_span += 1;
                }
                StringPart::Underline => {
                    group = np.y.wrapping_sub(6);
                    decorations.push((np.x, -group));
                    open_decor += 1;
                }
                StringPart::Overline => {
                    if let Some(StringPart::Text(next)) = parts.get(idx + 1) {
                        let mut g: i32 = 0;
                        for &c in next {
                            let h = glyph_height(doc, ffont, c);
                            if g < h {
                                g = h as i16 as i32;
                            }
                        }
                        group = (g + olinerise + np.y as i32) as i16;
                        decorations.push((np.x, -group));
                    }
                    open_decor += 1;
                }
                StringPart::HalfSpace | StringPart::QtrSpace => {
                    let mut addx = glyph_advance(doc, ffont, b' ');
                    addx >>= if matches!(part, StringPart::HalfSpace) {
                        1
                    } else {
                        2
                    };
                    np.x = np.x.wrapping_add(addx);
                    out.push_str(&format!("<tspan dx=\"{addx}\">"));
                    open_span += 1;
                }
                StringPart::Text(text) => {
                    // Flush the ASCII buffer, then raw bytes.
                    let fam = family(ffont);
                    let mut bytes: Vec<u8> = Vec::new();
                    if fam == "Symbol" {
                        for &c in text {
                            if (32..158).contains(&c) {
                                if let Some(s) = SYMBOL_HTML.get((c - 32) as usize) {
                                    bytes.extend_from_slice(s.as_bytes());
                                }
                            }
                        }
                    } else if flags(ffont) & 0xf80 == 0x100 {
                        for &c in text {
                            if c == b'&' {
                                bytes.extend_from_slice(b"&amp;");
                            } else if c >= 128 {
                                bytes.extend_from_slice(format!("&#{c};").as_bytes());
                            } else if c >= 32 {
                                bytes.push(c);
                            }
                        }
                    } else {
                        for &c in text {
                            if c == b'&' {
                                bytes.extend_from_slice(b"&amp;");
                            } else if c >= 161 {
                                if let Some(&cp) = STANDARD_HTML.get((c - 161) as usize) {
                                    if cp != 0 {
                                        bytes.extend_from_slice(format!("&#{cp};").as_bytes());
                                    }
                                }
                            } else if c >= 32 {
                                bytes.push(c);
                            }
                        }
                    }
                    raw.extend_from_slice(out.as_bytes());
                    out.clear();
                    raw.extend_from_slice(&bytes);
                    for &c in text {
                        np.x = np.x.wrapping_add(glyph_advance(doc, ffont, c));
                    }
                }
                _ => {}
            }
        }
        while open_span > 0 {
            out.push_str("</tspan>");
            open_span -= 1;
        }
        while open_text > 0 {
            out.push_str("</tspan>");
            open_text -= 1;
        }
        out.push_str("\n</text>");
        if !decorations.is_empty() {
            if open_decor != 0 {
                decorations.push((np.x, -group));
            }
            for pair in decorations.chunks_exact(2) {
                let [a, b] = [
                    pair.first().copied().unwrap_or_default(),
                    pair.get(1).copied().unwrap_or_default(),
                ];
                out.push_str(&format!(
                    "\n<line stroke-width=\"2\" stroke-linecap=\"square\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
                    a.0, a.1, b.0, b.1
                ));
            }
        }
        out.push_str("</g>\n");
        raw.extend_from_slice(out.as_bytes());
        self.out.extend_from_slice(&raw);
    }
}

/// `OutputSVG(filename, False)` for page `page`: the bytes `xcircuit::svg <file>` writes
/// with that page current. Returns an empty vector for a page that does not exist.
pub fn svg_export(doc: &mut Doc, eval: &mut dyn ExprEval, page: usize) -> Vec<u8> {
    svg_export_opt(doc, eval, page, false)
}

/// `OutputSVG` with the `-full` option (`fullscale`: width and height "100%").
pub fn svg_export_opt(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    page: usize,
    fullscale: bool,
) -> Vec<u8> {
    let Some(pg) = doc.pages.get(page) else {
        return Vec::new();
    };
    let Some(pinst) = pg.pageinst.clone() else {
        return Vec::new();
    };
    let wirewidth = pg.wirewidth;
    let outscale = pg.outscale;
    let cstyle = pg.coordstyle;
    let filename = pg.filename.clone().unwrap_or_else(|| "(null)".to_string());
    let name = doc.name(pinst.thisobject).to_string();
    let bb = pinst.bbox;

    let ctm = Matrix {
        a: 1.0,
        b: 0.0,
        c: -(bb.lowerleft.x as f32),
        d: 0.0,
        e: -1.0,
        f: (bb.lowerleft.y as i32 + bb.height as i32) as f32,
    };

    let mut head = String::new();
    head.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\"\n");
    head.push_str("   xmlns:xlink=\"http://www.w3.org/1999/xlink\"\n");
    head.push_str("   version=\"1.1\"\n");
    head.push_str(&format!("   id=\"{name}\" "));
    if fullscale {
        head.push_str("width=\"100%\" height=\"100%\" ");
    } else {
        let cscale = (outscale as f64 * if cstyle == CM { CMSCALE_D } else { INCHSCALE_D }) as f32;
        let div = if cstyle == CM { IN_CM_CONVERT } else { 72.0 };
        let unit = if cstyle == CM { "cm" } else { "in" };
        let outwidth = ((toplevelwidth(&pinst).0 as f32 * cscale) as f64 / div) as f32;
        let outheight = ((toplevelheight(&pinst).0 as f32 * cscale) as f64 / div) as f32;
        head.push_str(&format!(
            "width=\"{}{unit}\" height=\"{}{unit}\" ",
            fmt_g_prec(outwidth as f64, 3),
            fmt_g_prec(outheight as f64, 3)
        ));
    }
    head.push_str(&format!(
        " viewBox=\"{} {} {} {}\">\n",
        -PMARGIN,
        -PMARGIN,
        bb.width as i32 + PMARGIN,
        bb.height as i32 + PMARGIN
    ));
    head.push_str("<desc>\n");
    head.push_str(&format!("XCircuit Version {PROG_VERSION}\n"));
    let mut out = head.into_bytes();
    out.extend_from_slice(b"File \"");
    out.extend_from_slice(filename.as_bytes());
    out.extend_from_slice(format!("\" Page {}\n", page + 1).as_bytes());
    out.extend_from_slice(b"</desc>\n<g stroke=\"black\">\n");

    let mut svg = Svg {
        doc,
        out,
        wirewidth,
    };
    let mut top = pinst;
    svg.object(&ctm, &mut top, 0, FOREGROUND, eval);
    svg.out.extend_from_slice(b"</g>\n</svg>\n");
    svg.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_g() {
        assert_eq!(fmt_wg(1.0, 4), "   1");
        assert_eq!(fmt_wg(-0.0, 4), "  -0");
        assert_eq!(fmt_wg(126.0, 3), "126");
        assert_eq!(fmt_wg(26.0, 3), " 26");
    }

    #[test]
    fn flip() {
        let mut m = Matrix {
            a: -1.0,
            b: 0.0,
            c: 0.0,
            d: 0.0,
            e: 1.0,
            f: 0.0,
        };
        let a = flipadjust(FLIPINV, &mut m);
        assert_eq!(a, NOTLEFT | RIGHT | NOTBOTTOM | TOP);
        assert_eq!((m.a, m.e), (1.0, -1.0));
    }

    #[test]
    fn empty_doc() {
        let mut d = Doc::new();
        let out = svg_export(&mut d, &mut rxc_model::params::NoEval, 0);
        let s = String::from_utf8_lossy(&out);
        assert!(s.starts_with("<svg"));
        assert!(s.ends_with("</g>\n</svg>\n"));
        assert!(svg_export(&mut d, &mut rxc_model::params::NoEval, 99).is_empty());
    }
}
