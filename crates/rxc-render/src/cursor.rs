// SPDX-License-Identifier: MIT
//! The text cursor of a label being edited, for an editor window's overlay.
// Ported from xcircuit src/functions.c (UDrawTextLine)

use crate::svg::flipadjust;
use rxc_geom::Matrix;
use rxc_model::params::{resolve_string, ExprEval, ParamCtx};
use rxc_model::*;
use rxc_text::bbox::pinadjust;
use rxc_text::ulength_parts_stop;

/// The text cursor line of `label` before text position `tpos` (`areawin->textpos`),
/// as two points in device coordinates of `ctm` (the user-to-pixel transform of the
/// object the label is in, see [`crate::view_matrix`]): bottom, then top. `None` for a
/// label without a leading font or a non-finite result.
pub fn text_cursor_line(
    doc: &Doc,
    label: &Label,
    ctx: &ParamCtx<'_>,
    eval: &mut dyn ExprEval,
    tpos: usize,
    ctm: &Matrix,
) -> Option<[(f32, f32); 2]> {
    if doc.fonts.is_empty() || !matches!(label.string.first(), Some(StringPart::Font(_))) {
        return None;
    }
    let mut lctm = *ctm;
    lctm.pre_mult(label.position, label.scale, label.rotation);
    let tmpanchor = flipadjust(label.anchor, &mut lctm);
    // ULength measures the string with its parameters substituted, so do the same for
    // both the full extents and the extents up to the cursor.
    let parts = resolve_string(&label.string, ctx, false, eval);
    let full = ulength_parts_stop(doc, &parts, 0);
    let maxwidth = full.maxwidth;
    let xbase = full.base as i32;
    let stop = i32::try_from(tpos.min(1 << 20)).unwrap_or(1).max(1);
    let ext = ulength_parts_stop(doc, &parts, stop);
    let x = (if tmpanchor & NOTLEFT != 0 {
        if tmpanchor & RIGHT != 0 {
            -maxwidth
        } else {
            -maxwidth >> 1
        }
    } else {
        0
    }) + ext.width as i32;
    let y = (if tmpanchor & NOTBOTTOM != 0 {
        if tmpanchor & TOP != 0 {
            -(ext.ascent as i32)
        } else {
            -(ext.ascent as i32 + xbase) / 2
        }
    } else {
        -xbase
    }) + ext.base as i32
        - 3;
    let clamp = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    let mut p0 = Point::new(clamp(x), clamp(y));
    let mut p1 = Point::new(clamp(x), clamp(y + TEXTHEIGHT + 6));
    if label.pin != 0 {
        pinadjust(tmpanchor, &mut p0, 1);
        pinadjust(tmpanchor, &mut p1, 1);
    }
    let t = |p: Point| {
        (
            lctm.a * p.x as f32 + lctm.b * p.y as f32 + lctm.c,
            lctm.d * p.x as f32 + lctm.e * p.y as f32 + lctm.f,
        )
    };
    let (a, b) = (t(p0), t(p1));
    [a.0, a.1, b.0, b.1]
        .iter()
        .all(|v| v.is_finite())
        .then_some([a, b])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxc_model::params::NoEval;

    #[test]
    fn no_font_no_cursor() {
        let doc = Doc::default();
        let l = Label {
            position: Point::new(0, 0),
            rotation: 0.0,
            scale: 1.0,
            anchor: 0,
            pin: 0,
            string: vec![StringPart::Text("x".into())],
        };
        let ctx = ParamCtx {
            objparams: &[],
            inst: None,
        };
        let m = crate::view_matrix(1.0, 0.0, 0.0, 100.0);
        assert!(text_cursor_line(&doc, &l, &ctx, &mut NoEval, 1, &m).is_none());
    }
}
