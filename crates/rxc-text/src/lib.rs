// SPDX-License-Identifier: MIT
//! rxc-text (L1): XCircuit text metrics and element bounding boxes.
//!
//! Text is measured with the glyph objects of XCircuit's vector fonts, which is what the
//! C program does when Cairo has no matching PostScript font (the reference build).
//! Ported from xcircuit src/text.c (ULength), src/cairo.c (xc_cairo_set_fontinfo, stroke
//! font fallback) and src/functions.c (labelbbox, objinstbbox, graphicbbox, calcextents,
//! calcbboxsingle, calcbboxinst, calcbboxvalues, toplevelwidth, toplevelheight,
//! extendschembbox, pinadjust).

pub mod bbox;
pub mod margin;

use rxc_model::params::{has_params, resolve_string, ExprEval, ParamCtx};
use rxc_model::*;

/// `TextExtents`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextExtents {
    pub width: i16,
    pub ascent: i16,
    pub descent: i16,
    pub base: i16,
    pub maxwidth: i32,
}

/// Glyph metrics (advance, top, bottom) of character `c` in font `f`, from the glyph
/// object's bounding box (the stroke-font fallback of `xc_cairo_set_fontinfo`).
pub fn glyph_metrics(doc: &Doc, f: usize, c: u8) -> (f64, f64, f64) {
    let Some(font) = doc.fonts.get(f) else {
        return (0.0, 0.0, 0.0);
    };
    let Some(Some(gid)) = font.encoding.get(c as usize) else {
        return (0.0, 0.0, 0.0);
    };
    let Some(g) = doc.obj(*gid) else {
        return (0.0, 0.0, 0.0);
    };
    let b = g.bbox;
    let top = (b.lowerleft.y as i32 + b.height as i32) as f64;
    let bottom = b.lowerleft.y as f64;
    let advance = (b.lowerleft.x as i32 + b.width as i32) as f64;
    (advance, top, bottom)
}

#[inline]
fn fmax(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

/// `ULength`: extents of a label (no text break, no stop position).
pub fn ulength(
    doc: &Doc,
    label: &Label,
    ctx: &ParamCtx<'_>,
    eval: &mut dyn ExprEval,
) -> TextExtents {
    let ret = TextExtents::default();
    if doc.fonts.is_empty() {
        return ret;
    }
    if !matches!(label.string.first(), Some(StringPart::Font(_))) {
        return ret;
    }
    if !has_params(&label.string) {
        return ulength_parts(doc, &label.string);
    }
    let parts = resolve_string(&label.string, ctx, false, eval);
    ulength_parts(doc, &parts)
}

/// `ULength` on an already resolved string.
pub fn ulength_parts(doc: &Doc, parts: &[StringPart]) -> TextExtents {
    ulength_parts_stop(doc, parts, 0)
}

/// `ULength` with `tlinfo->dostop`: stop measuring at character position `dostop`
/// (0 = measure everything).
pub fn ulength_parts_stop(doc: &Doc, parts: &[StringPart], dostop: i32) -> TextExtents {
    let mut locpos: i32 = 0;
    let mut ret = TextExtents::default();
    let mut natscale: f32 = 1.0;
    let oldscale: f32 = natscale;
    let mut strscale: f32 = natscale;
    let mut locscale: f32 = 1.0;
    let mut xtotal: f32 = 0.5;
    let mut ykern: f32 = 0.0;
    let mut font: Option<usize> = None;
    let mut tabstops: Vec<i16> = Vec::new();
    let subscale = SUBSCALE_D;

    for p in parts {
        match p {
            StringPart::Superscript => {
                natscale = (natscale as f64 * subscale) as f32;
                strscale = natscale;
                ykern += TEXTHEIGHT as f32 * natscale;
            }
            StringPart::Subscript => {
                natscale = (natscale as f64 * subscale) as f32;
                strscale = natscale;
                ykern = (ykern as f64 - (TEXTHEIGHT as f32 * natscale) as f64 / 2.0) as f32;
            }
            StringPart::NormalScript => {
                natscale = oldscale;
                strscale = oldscale;
                ykern = 0.0;
            }
            StringPart::Return(_) => {
                natscale = oldscale;
                strscale = oldscale;
                ykern = 0.0;
                ret.base = (ret.base as i32 - BASELINE) as i16;
                ret.maxwidth = ret.maxwidth.max(ret.width as i32);
                ret.maxwidth = fmax(ret.maxwidth as f32, xtotal) as i32;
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
                for t in tabstops.iter().rev() {
                    if (*t as f32) < xtotal {
                        xtotal = *t as f32;
                        break;
                    }
                }
            }
            StringPart::TabForward => {
                for t in tabstops.iter() {
                    if (*t as f32) > xtotal {
                        xtotal = *t as f32;
                        break;
                    }
                }
            }
            StringPart::TabStop => tabstops.push(rxc_geom::to_short(xtotal as f64)),
            StringPart::Scale(s) => strscale = natscale * *s,
            StringPart::Kern(kx, ky) => {
                xtotal += *kx as f32;
                ykern += *ky as f32;
            }
            StringPart::Font(f) => {
                if (*f as usize) < doc.fonts.len() && *f >= 0 {
                    font = Some(*f as usize);
                    locscale = doc.fonts.get(*f as usize).map(|x| x.scale).unwrap_or(1.0);
                    if ykern == 0.0 {
                        natscale = locscale;
                    }
                }
            }
            StringPart::Text(t) => {
                if let Some(f) = font {
                    for &c in t {
                        if dostop != 0 && locpos >= dostop {
                            break;
                        }
                        locpos += 1;
                        let (adv, top, bottom) = glyph_metrics(doc, f, c);
                        let (adv, top, bottom) = (adv as f32, top as f32, bottom as f32);
                        xtotal += adv * locscale * strscale;
                        let a = rxc_geom::to_short(
                            (ret.base as f32 + ykern + top * locscale * strscale) as f64,
                        );
                        ret.ascent = ret.ascent.max(a);
                        let d = rxc_geom::to_short(
                            (ret.base as f32 + ykern + bottom * locscale * strscale) as f64,
                        );
                        ret.descent = ret.descent.min(d);
                    }
                }
            }
            _ => {}
        }
        if !matches!(p, StringPart::Text(_)) {
            locpos += 1;
        }
        if dostop != 0 && locpos >= dostop {
            break;
        }
    }
    ret.width = rxc_geom::to_short(fmax(ret.width as f32, xtotal) as f64);
    ret.maxwidth = fmax(ret.maxwidth as f32, xtotal) as i32;
    ret
}

/// `SUBSCALE` as the C `double` constant.
pub const SUBSCALE_D: f64 = 0.67;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_label() {
        let d = Doc::new();
        let l = Label {
            position: Point::default(),
            rotation: 0.0,
            scale: 1.0,
            anchor: 0,
            pin: 0,
            string: vec![],
        };
        let ctx = ParamCtx {
            objparams: &[],
            inst: None,
        };
        assert_eq!(
            ulength(&d, &l, &ctx, &mut rxc_model::params::NoEval),
            TextExtents::default()
        );
    }
}
