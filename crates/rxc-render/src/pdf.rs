// SPDX-License-Identifier: MIT
//! PDF export of pages (P3-4).
//!
//! An addition to XCircuit: the C program writes PostScript only, and PDF has to be made
//! with an external converter. Pages are drawn by the same port of `UDrawObject` as the
//! raster renderer ([`crate::raster`]), into a PDF content stream written with
//! `pdf-writer`, so the PDF looks like the PNG and SVG outputs:
//!
//! - the page size is the size the SVG export declares (inches or cm at 72 pt/inch), with
//!   the SVG view box fitted and centered;
//! - lines keep XCircuit's widths, caps, joins and dashes as PDF stroke parameters;
//! - fills, stipples (as opacity, like Cairo) and clip masks are PDF fills, graphic
//!   states and clip paths;
//! - text is drawn with XCircuit's vector fonts as stroked paths (so it is not
//!   selectable text);
//! - graphic images are embedded as RGB image objects; images and page contents are
//!   Flate-compressed.
//!
//! Curves are flattened in device space; the device space is [`OVERSAMPLE`] times finer
//! than the page's points, which keeps the polylines within 1/100 pt of the curves.
//!
//! The output has no dates or random IDs, so the same document gives the same bytes.

use crate::canvas::P;
use crate::raster::{default_size, page_frame, tf, Renderer, Surface};
use crate::stroke::{Cap, Join, StrokeStyle};
use crate::zlib::zlib_compress;
use pdf_writer::types::{LineCapStyle, LineJoinStyle};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use rxc_geom::Matrix;
use rxc_model::params::ExprEval;
use rxc_model::{Doc, FOREGROUND};

/// Device units per PDF point.
pub const OVERSAMPLE: f32 = 16.0;
/// Coordinates are clamped to this range (device units).
const COORD_LIMIT: f32 = 1.0e8;
/// Page size used when there is nothing to draw (US Letter, points).
const BLANK_PAGE: (f32, f32) = (612.0, 792.0);

/// The PDF of the pages `pages` (0-based page numbers, in this order; missing or empty
/// pages are skipped). With no page to draw, the PDF holds one blank Letter page.
/// Parameter values are substituted while drawing, as `svg_export` does.
pub fn pdf_export(doc: &mut Doc, eval: &mut dyn ExprEval, pages: &[usize]) -> Vec<u8> {
    let mut drawn: Vec<PageOut> = Vec::new();
    for &page in pages {
        if let Some(p) = render_page(doc, eval, page) {
            drawn.push(p);
        }
    }
    if drawn.is_empty() {
        drawn.push(PageOut {
            size: BLANK_PAGE,
            content: Content::new().finish().to_vec(),
            images: Vec::new(),
            alphas: Vec::new(),
        });
    }
    write_pdf(doc, &drawn)
}

/// The PDF of every page of the document that has something on it.
pub fn pdf_export_all(doc: &mut Doc, eval: &mut dyn ExprEval) -> Vec<u8> {
    let pages: Vec<usize> = (0..doc.pages.len()).collect();
    pdf_export(doc, eval, &pages)
}

/// One drawn page: size in points, content stream, and the resources it uses.
struct PageOut {
    size: (f32, f32),
    content: Vec<u8>,
    /// `doc.images` indices; the content names them `Im<n>` by position.
    images: Vec<usize>,
    /// Fill opacities in 1/1000; the content names them `GS<n>` by position.
    alphas: Vec<u16>,
}

fn render_page(doc: &mut Doc, eval: &mut dyn ExprEval, page: usize) -> Option<PageOut> {
    doc.pages.get(page)?.pageinst.as_ref()?;
    let (wpt, hpt) = default_size(doc, page, 72.0)?;
    let (wpt, hpt) = (wpt as f32, hpt as f32);
    let (ctm, pinst, wirewidth) = page_frame(doc, page, wpt * OVERSAMPLE, hpt * OVERSAMPLE)?;
    let mut c = Content::new();
    // device space (y down, OVERSAMPLE units per point) to PDF space (y up, points)
    c.transform([1.0 / OVERSAMPLE, 0.0, 0.0, -1.0 / OVERSAMPLE, 0.0, hpt]);
    c.set_miter_limit(10.0);
    let mut r = Renderer {
        doc,
        out: PdfSurface {
            c,
            images: Vec::new(),
            alphas: Vec::new(),
            depth: 0,
        },
        marks: None,
    };
    let mut top = pinst;
    r.object(&ctm, &mut top, 0, FOREGROUND, wirewidth, eval);
    let mut out = r.out;
    while out.depth > 0 {
        out.c.restore_state();
        out.depth -= 1;
    }
    Some(PageOut {
        size: (wpt, hpt),
        content: out.c.finish().to_vec(),
        images: out.images,
        alphas: out.alphas,
    })
}

fn write_pdf(doc: &Doc, pages: &[PageOut]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let mut next = 1;
    let mut alloc = || {
        let r = Ref::new(next);
        next += 1;
        r
    };
    let catalog_id = alloc();
    let tree_id = alloc();
    let info_id = alloc();

    // shared resources: one object per image and per opacity
    let mut image_refs: Vec<(usize, Ref)> = Vec::new();
    let mut alpha_refs: Vec<(u16, Ref)> = Vec::new();
    for p in pages {
        for &i in &p.images {
            if !image_refs.iter().any(|(k, _)| *k == i) {
                image_refs.push((i, alloc()));
            }
        }
        for &a in &p.alphas {
            if !alpha_refs.iter().any(|(k, _)| *k == a) {
                alpha_refs.push((a, alloc()));
            }
        }
    }
    let page_ids: Vec<(Ref, Ref)> = pages.iter().map(|_| (alloc(), alloc())).collect();

    pdf.catalog(catalog_id).pages(tree_id);
    pdf.pages(tree_id)
        .kids(page_ids.iter().map(|(p, _)| *p))
        .count(page_ids.len() as i32);
    pdf.document_info(info_id)
        .producer(TextStr("Rxcircuit"))
        .creator(TextStr("Rxcircuit (XCircuit)"));

    for (p, (page_id, content_id)) in pages.iter().zip(&page_ids) {
        let mut page = pdf.page(*page_id);
        page.media_box(Rect::new(0.0, 0.0, p.size.0, p.size.1));
        page.parent(tree_id);
        page.contents(*content_id);
        {
            let mut res = page.resources();
            if !p.images.is_empty() {
                let mut xo = res.x_objects();
                for (n, i) in p.images.iter().enumerate() {
                    if let Some((_, r)) = image_refs.iter().find(|(k, _)| k == i) {
                        let name = format!("Im{n}");
                        xo.pair(Name(name.as_bytes()), *r);
                    }
                }
            }
            if !p.alphas.is_empty() {
                let mut gs = res.ext_g_states();
                for (n, a) in p.alphas.iter().enumerate() {
                    if let Some((_, r)) = alpha_refs.iter().find(|(k, _)| k == a) {
                        let name = format!("GS{n}");
                        gs.pair(Name(name.as_bytes()), *r);
                    }
                }
            }
        }
        page.finish();
        let packed = zlib_compress(&p.content);
        pdf.stream(*content_id, &packed).filter(Filter::FlateDecode);
    }

    for (i, r) in &image_refs {
        let Some(img) = doc.images.get(*i) else {
            continue;
        };
        let n = img.width as usize * img.height as usize * 3;
        let Some(rgb) = img.rgb.get(..n) else {
            continue;
        };
        let data = zlib_compress(rgb);
        let mut x = pdf.image_xobject(*r, &data);
        x.filter(Filter::FlateDecode);
        x.width(img.width.min(i32::MAX as u32) as i32);
        x.height(img.height.min(i32::MAX as u32) as i32);
        x.color_space().device_rgb();
        x.bits_per_component(8);
        x.finish();
    }
    for (a, r) in &alpha_refs {
        pdf.ext_graphics(*r)
            .non_stroking_alpha(*a as f32 / 1000.0)
            .stroking_alpha(*a as f32 / 1000.0);
    }
    pdf.finish()
}

/// The PDF surface: drawing operations become content-stream operators.
struct PdfSurface {
    c: Content,
    images: Vec<usize>,
    alphas: Vec<u16>,
    /// Open `q` levels from [`Surface::save`].
    depth: usize,
}

fn coord(v: f32) -> Option<f32> {
    v.is_finite().then(|| v.clamp(-COORD_LIMIT, COORD_LIMIT))
}

impl PdfSurface {
    /// Append the polygons as subpaths; false if nothing was appended.
    fn path(&mut self, polys: &[Vec<P>], close: bool) -> bool {
        let mut any = false;
        for poly in polys {
            let pts: Vec<(f32, f32)> = poly
                .iter()
                .filter_map(|p| Some((coord(p.x)?, coord(p.y)?)))
                .collect();
            let Some(&(x0, y0)) = pts.first() else {
                continue;
            };
            self.c.move_to(x0, y0);
            if pts.len() == 1 {
                // a zero-length segment still gets caps
                self.c.line_to(x0, y0);
            }
            for &(x, y) in pts.iter().skip(1) {
                self.c.line_to(x, y);
            }
            if close {
                self.c.close_path();
            }
            any = true;
        }
        any
    }

    fn rgb(c: [u8; 3]) -> (f32, f32, f32) {
        (
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
        )
    }
}

impl Surface for PdfSurface {
    fn fill(&mut self, polys: &[Vec<P>], rgb: [u8; 3], alpha: f32) {
        if alpha.is_nan() || alpha <= 0.0 {
            return;
        }
        let key = (alpha.min(1.0) * 1000.0).round() as u16;
        let translucent = key < 1000;
        if translucent {
            self.c.save_state();
            let n = match self.alphas.iter().position(|a| *a == key) {
                Some(n) => n,
                None => {
                    self.alphas.push(key);
                    self.alphas.len() - 1
                }
            };
            let name = format!("GS{n}");
            self.c.set_parameters(Name(name.as_bytes()));
        }
        let (r, g, b) = Self::rgb(rgb);
        self.c.set_fill_rgb(r, g, b);
        if self.path(polys, true) {
            self.c.fill_nonzero();
        }
        if translucent {
            self.c.restore_state();
        }
    }

    fn stroke(&mut self, pts: &[P], closed: bool, st: &StrokeStyle, rgb: [u8; 3]) {
        if !st.width.is_finite() || st.width <= 0.0 {
            return;
        }
        let (r, g, b) = Self::rgb(rgb);
        self.c.set_stroke_rgb(r, g, b);
        self.c.set_line_width(st.width.min(COORD_LIMIT));
        self.c.set_line_cap(match st.cap {
            Cap::Butt => LineCapStyle::ButtCap,
            Cap::Round => LineCapStyle::RoundCap,
            Cap::Square => LineCapStyle::ProjectingSquareCap,
        });
        self.c.set_line_join(match st.join {
            Join::Miter => LineJoinStyle::MiterJoin,
            Join::Round => LineJoinStyle::RoundJoin,
            Join::Bevel => LineJoinStyle::BevelJoin,
        });
        match st.dash {
            Some([on, off]) if on.is_finite() && off.is_finite() && on + off > 0.0 => {
                self.c.set_dash_pattern([on, off], 0.0);
            }
            _ => {
                self.c.set_dash_pattern([], 0.0);
            }
        }
        if self.path(&[pts.to_vec()], closed) {
            self.c.stroke();
        }
    }

    fn clip(&mut self, polys: &[Vec<P>]) {
        if !self.path(polys, true) {
            // an empty clip region
            self.c.move_to(0.0, 0.0);
            self.c.line_to(0.0, 0.0);
            self.c.close_path();
        }
        self.c.clip_nonzero();
        self.c.end_path();
    }

    fn save(&mut self) {
        self.c.save_state();
        self.depth += 1;
    }

    fn restore(&mut self) {
        if self.depth > 0 {
            self.c.restore_state();
            self.depth -= 1;
        }
    }

    fn image(&mut self, lm: &Matrix, img: &rxc_model::Image, index: usize) {
        let (iw, ih) = (img.width as f32, img.height as f32);
        // the unit square of the image (row 0 at the top) onto the image rectangle
        let o = tf(lm, -iw / 2.0, -ih / 2.0);
        let m = [lm.a * iw, lm.d * iw, lm.b * ih, lm.e * ih, o.x, o.y];
        if m.iter().any(|v| !v.is_finite()) {
            return;
        }
        let n = match self.images.iter().position(|i| *i == index) {
            Some(n) => n,
            None => {
                self.images.push(index);
                self.images.len() - 1
            }
        };
        let name = format!("Im{n}");
        self.c.save_state();
        self.c.transform(m);
        self.c.x_object(Name(name.as_bytes()));
        self.c.restore_state();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxc_model::params::NoEval;

    #[test]
    fn no_drawable_page_gives_one_blank_page() {
        let mut d = Doc::new();
        let pdf = pdf_export(&mut d, &mut NoEval, &[99, 100]);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1."));
        assert!(text.contains("/Count 1"));
        assert!(text.contains("/MediaBox [0 0 612 792]"));
        assert!(text.trim_end().ends_with("%%EOF"));
    }

    #[test]
    fn surface_operators() {
        let mut s = PdfSurface {
            c: Content::new(),
            images: Vec::new(),
            alphas: Vec::new(),
            depth: 0,
        };
        let sq = vec![vec![
            P::new(0.0, 0.0),
            P::new(10.0, 0.0),
            P::new(f32::NAN, 3.0),
            P::new(10.0, 10.0),
        ]];
        s.fill(&sq, [255, 0, 0], 1.0);
        s.fill(&sq, [0, 0, 255], 0.25);
        s.fill(&sq, [0, 0, 255], 0.25);
        let st = StrokeStyle {
            width: 2.0,
            cap: Cap::Butt,
            join: Join::Bevel,
            dash: Some([8.0, 8.0]),
        };
        s.stroke(&sq[0], false, &st, [0, 0, 0]);
        s.save();
        s.clip(&[]);
        s.save();
        assert_eq!(s.depth, 2);
        s.restore();
        s.restore();
        s.restore();
        assert_eq!(s.depth, 0);
        assert_eq!(s.alphas, vec![250]);
        let out = String::from_utf8_lossy(&s.c.finish()).to_string();
        assert!(out.contains("1 0 0 rg"));
        assert!(out.contains("/GS0 gs"));
        assert!(out.contains("[8 8] 0 d"));
        assert!(!out.contains("NaN"));
        let ops: Vec<&str> = out.split_whitespace().collect();
        let count = |op: &str| ops.iter().filter(|o| **o == op).count();
        assert_eq!(count("q"), 4);
        assert_eq!(count("Q"), 4);
    }
}
