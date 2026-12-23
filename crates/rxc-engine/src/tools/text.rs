// SPDX-License-Identifier: MIT
//! Label entry and editing (`TEXT_MODE`, `ETEXT_MODE`).
//!
//! Ported from xcircuit src/elements.c (textbutton, labeldefaults, labeltext,
//! textreturn, reanchor) and src/events.c (edit, for labels).

use super::{EFONTCAT_MODE, FONTCAT_MODE};
use crate::text::{FontChange, TextKey};
use crate::{Engine, Undo, COPY_MODE, MOVE_MODE, NORMAL_MODE};
use crate::{ETEXT_MODE, TEXT_MODE};
use rxc_model::params::ExprEval;
use rxc_model::*;

impl Engine {
    /// `textbutton`: start a new label at `p` (text, pin, global pin or info label).
    // Ported from xcircuit src/elements.c (textbutton, labeldefaults)
    pub(crate) fn textbutton(&mut self, pin: u8, p: Point) -> bool {
        let u = self.snap(p);
        let e = self.new_label(Vec::new(), pin, u);
        self.unselect_all();
        if !self.live_begin("Text") {
            return false;
        }
        let Some(obj) = self.tool.live.as_ref().map(|l| l.obj) else {
            return false;
        };
        let (_, idx) = self.push_part(obj, e);
        self.sel = vec![idx];
        self.textpos = 1;
        self.textend = 0;
        self.tool.origin = u;
        self.eventmode = TEXT_MODE;
        true
    }

    /// Edit the selected label (`edit` for labels): the text cursor goes to the
    /// character nearest the pointer.
    // Ported from xcircuit src/events.c (edit)
    pub(crate) fn start_etext(&mut self, p: Point, eval: &mut dyn ExprEval) -> bool {
        let Some(i) = self.editpart() else {
            return false;
        };
        let Some(Kind::Label(l)) = self.part_ref(i).map(|e| e.kind.clone()) else {
            return false;
        };
        if !self.live_begin("Edit text") {
            return false;
        }
        // A text selection made with the selection box is kept (Delete removes it).
        if self.textend == 0 || self.textpos <= self.textend {
            self.textpos = self.nearest_textpos(&l, p, eval);
            self.textend = 0;
        }
        self.eventmode = ETEXT_MODE;
        true
    }

    /// The text position nearest to `p` (`edit` on a label: `ULength` with `tbreak`),
    /// through parameter text and line breaks.
    // Ported from xcircuit src/events.c (edit: LABEL) and src/text.c (ULength: tbreak)
    fn nearest_textpos(&mut self, l: &Label, p: Point, eval: &mut dyn ExprEval) -> usize {
        let Some(es) = self.edit_string() else {
            return 1;
        };
        let parts: Vec<StringPart> = es.slots(eval).into_iter().map(|s| s.1).collect();
        let slen = crate::text::slot_length(&es.slots(eval)).max(1);
        if self.doc.fonts.is_empty() || !matches!(parts.first(), Some(StringPart::Font(_))) {
            return 1;
        }
        let Some(mut q) = rxc_geom::inv_transform_points(&[p], l.position, l.scale, l.rotation)
            .first()
            .copied()
        else {
            return slen as usize;
        };
        let full = rxc_text::ulength_parts(&self.doc, &parts);
        let ax = if l.anchor & NOTLEFT != 0 {
            if l.anchor & RIGHT != 0 {
                full.maxwidth
            } else {
                full.maxwidth >> 1
            }
        } else {
            0
        };
        let ay = if l.anchor & NOTBOTTOM != 0 {
            if l.anchor & TOP != 0 {
                full.ascent as i32
            } else {
                (full.ascent as i32 + full.base as i32) >> 1
            }
        } else {
            full.base as i32
        };
        let s16 = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        q.x = s16(q.x as i32 + ax);
        q.y = s16(q.y as i32 + ay);
        if l.pin != 0 {
            let mut t = Point::new(q.x, 0);
            rxc_text::bbox::pinadjust(l.anchor, &mut t, -1);
            q.x = t.x;
        }
        let (pad, _) = line_padding(&self.doc, &parts, 0);
        tbreak_position(&self.doc, &parts, l.anchor, &pad, q, slen) as usize
    }

    /// `labeltext` for the tools: the editing keys go to [`Engine::labeltext`]
    /// (crate::text); Return finishes the operation with one undo step.
    // Ported from xcircuit src/elements.c (labeltext)
    pub(crate) fn tool_labeltext(&mut self, key: TextKey, eval: &mut dyn ExprEval) -> bool {
        let mode = self.eventmode;
        if mode != TEXT_MODE && mode != ETEXT_MODE {
            return false;
        }
        if self.tool.live.is_none() {
            // Text mode entered by a script command: plain editing, no tool operation.
            return self.labeltext(key, eval);
        }
        if self.editpart().is_none() {
            return false;
        }
        if key == TextKey::Return {
            return self.text_finish(eval);
        }
        self.labeltext(key, eval)
    }

    /// Return in a text mode (`labeltext(TEXT_RETURN)`): keep the label (one undo
    /// step), or drop it if it has no text (an edited label that became empty is
    /// deleted).
    fn text_finish(&mut self, eval: &mut dyn ExprEval) -> bool {
        let mode = self.eventmode;
        let hasstuff = self
            .editpart()
            .and_then(|i| self.part_ref(i))
            .and_then(|e| e.as_label())
            .is_some_and(|l| {
                l.string
                    .iter()
                    .any(|p| matches!(p, StringPart::Text(_) | StringPart::ParamStart(_)))
            });
        if hasstuff {
            if mode == ETEXT_MODE {
                self.changeotherpins();
            }
            self.live_commit(&[], eval);
        } else if mode == ETEXT_MODE {
            let r: Vec<usize> = self.editpart().into_iter().collect();
            self.live_commit(&r, eval);
        } else {
            self.live_cancel();
        }
        self.eventmode = NORMAL_MODE;
        self.unselect_all();
        true
    }

    /// `reanchor`: set the anchoring of the label being edited, or of the selected
    /// labels (value 0-8: the keypad layout).
    // Ported from xcircuit src/elements.c (reanchor)
    pub(crate) fn reanchor(&mut self, value: i16, eval: &mut dyn ExprEval) -> bool {
        const TRANSANCHOR: [u16; 9] = [15, 13, 12, 7, 5, 4, 3, 1, 0];
        let Some(&a) = usize::try_from(value).ok().and_then(|v| TRANSANCHOR.get(v)) else {
            return false;
        };
        let set = |l: &mut Label| l.anchor = a | (l.anchor & NONANCHORFIELD);
        if self.eventmode == TEXT_MODE || self.eventmode == ETEXT_MODE {
            let Some(i) = self.editpart() else {
                return false;
            };
            if let Some(Kind::Label(l)) = self.live_part_mut(i).map(|e| &mut e.kind) {
                set(l);
                return true;
            }
            return false;
        }
        let live = self.eventmode == MOVE_MODE || self.eventmode == COPY_MODE;
        let pre = !self.sel.is_empty();
        if !pre {
            self.select_element(LABEL as i32, eval);
        }
        let labels: Vec<usize> = self
            .sel
            .clone()
            .into_iter()
            .filter(|&k| matches!(self.top_part(k).map(|e| &e.kind), Some(Kind::Label(_))))
            .collect();
        if labels.is_empty() {
            self.wprintf("No labels chosen to reanchor");
            return false;
        }
        let apply = |e: &mut Engine| {
            for k in &labels {
                if let Some(Kind::Label(l)) = e.top_part_mut(*k).map(|x| &mut x.kind) {
                    set(l);
                }
            }
        };
        if live {
            apply(self);
        } else {
            let _ = self.atomic("Anchor", Undo::Record, |e| {
                apply(e);
                e.calcbbox_top(eval);
                Ok(())
            });
            if !pre {
                self.unselect_all();
            }
        }
        true
    }

    /// A font change from the key bindings: in the text modes part of the edit in
    /// progress, otherwise one undo step.
    pub(crate) fn tool_change_font(&mut self, ch: FontChange, eval: &mut dyn ExprEval) -> bool {
        if self.eventmode == TEXT_MODE || self.eventmode == ETEXT_MODE {
            return self.change_font(ch, eval);
        }
        self.atomic("Font", Undo::Record, |e| Ok(e.change_font(ch, eval)))
            .unwrap_or(false)
    }

    /// `dospecial`: open the special-character chooser for the font at the text
    /// cursor (FONTCAT_MODE / EFONTCAT_MODE). The UI receives a "Special" request
    /// whose value is the font index and answers with [`Engine::special_char`].
    /// Returns false for LaTeX labels (their backslashes are typed as text).
    // Ported from xcircuit src/menucalls.c (dospecial) and src/libraries.c (startcatalog)
    pub fn dospecial(&mut self, at: Point, eval: &mut dyn ExprEval) -> bool {
        if self.eventmode != TEXT_MODE && self.eventmode != ETEXT_MODE {
            return false;
        }
        let latex = self
            .editpart()
            .and_then(|i| self.part_ref(i))
            .and_then(|e| e.as_label())
            .is_some_and(|l| l.anchor & LATEXLABEL != 0);
        if latex {
            return false;
        }
        let tp = self.textpos as i32;
        let cfont = self.findcurfont(tp, eval).max(0);
        self.eventmode = if self.eventmode == TEXT_MODE {
            FONTCAT_MODE
        } else {
            EFONTCAT_MODE
        };
        self.tool.special_font = Some(cfont);
        self.request("Special", cfont.min(i16::MAX as i32) as i16, at)
    }

    /// The font whose characters the special-character chooser shows, while one is
    /// open ([`Engine::dospecial`]).
    pub fn special_pending(&self) -> Option<i32> {
        if self.eventmode == FONTCAT_MODE || self.eventmode == EFONTCAT_MODE {
            Some(self.tool.special_font.unwrap_or(0))
        } else {
            None
        }
    }

    /// Answer the special-character chooser (`fontcat_op`): insert character `code`
    /// (None or 0: nothing) at the text cursor and return to the text mode.
    // Ported from xcircuit src/text.c (fontcat_op)
    pub fn special_char(&mut self, code: Option<u8>, eval: &mut dyn ExprEval) -> bool {
        let m = self.eventmode;
        if m != FONTCAT_MODE && m != EFONTCAT_MODE {
            return false;
        }
        self.eventmode = if m == FONTCAT_MODE {
            TEXT_MODE
        } else {
            ETEXT_MODE
        };
        self.tool.special_font = None;
        match code {
            Some(c) if c != 0 => self.tool_labeltext(TextKey::Char(c), eval),
            _ => true,
        }
    }
}

/// `stringcomp == 0`: two label strings are the same (line-break flags aside).
fn same_string(a: &[StringPart], b: &[StringPart]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (x, y) {
            (StringPart::Return(_), StringPart::Return(_)) => true,
            _ => x == y,
        })
}

impl Engine {
    /// The pin-renaming part of `labeltext(TEXT_RETURN)`: an edited pin label of a
    /// schematic or symbol with a matching symbol or schematic renames the pins of
    /// that other view that had the old name, if the old and the new name are unique
    /// in the current object (`findlabelcopy`, `changeotherpins`).
    // Ported from xcircuit src/elements.c (labeltext: TEXT_RETURN, findlabelcopy) and src/schema.c (changeotherpins)
    pub(crate) fn changeotherpins(&mut self) {
        let Some(i) = self.editpart() else { return };
        let Some(live) = self.tool.live.as_ref() else {
            return;
        };
        let obj = live.obj;
        let Some(old) = live
            .saved
            .obj(obj)
            .and_then(|o| o.parts.get(i))
            .and_then(|e| e.as_label())
            .map(|l| l.string.clone())
        else {
            return;
        };
        let Some(o) = self.doc.obj(obj) else { return };
        let Some(cur) = o.parts.get(i).and_then(|e| e.as_label()).cloned() else {
            return;
        };
        if cur.pin != LOCAL || same_string(&cur.string, &old) {
            return;
        }
        let Some(other) = o.symschem else { return };
        if self.doc.obj(other).is_none_or(|x| x.schemtype == PRIMARY) {
            return;
        }
        let topst = o.schemtype;
        let copy = |s: &[StringPart]| {
            o.parts.iter().enumerate().any(|(k, e)| {
                k != i
                    && e.as_label()
                        .is_some_and(|l| l.pin == LOCAL && same_string(&l.string, s))
            })
        };
        if copy(&old) || copy(&cur.string) {
            return;
        }
        let mut n = 0;
        if let Some(ob) = self.doc.obj_mut(other) {
            for e in &mut ob.parts {
                if let Kind::Label(l) = &mut e.kind {
                    if l.pin == LOCAL && same_string(&l.string, &old) {
                        l.string = cur.string.clone();
                        n += 1;
                    }
                }
            }
        }
        if n > 0 {
            if topst == PRIMARY || topst == SECONDARY {
                self.wprintf("Changed corresponding pin in associated symbol");
            } else {
                self.wprintf("Changed corresponding pin in associated schematic");
            }
            self.incr_changes(other);
        }
    }
}

/// Positions (`findstringpart` counting) at which each part of a resolved string starts.
fn part_positions(parts: &[StringPart]) -> Vec<i32> {
    let mut v = Vec::with_capacity(parts.len());
    let mut pos = 0i32;
    for p in parts {
        v.push(pos);
        pos += match p {
            StringPart::Text(t) => t.len() as i32,
            _ => 1,
        };
    }
    v
}

/// `TextLinesInfo.padding` and `line` of `ULength`: per line of a multi-line label, the
/// difference between the widest line and this one (None for a single line), and the
/// line `ULength` stops on for `dostop`.
// Ported from xcircuit src/text.c (ULength: tlinfo padding and line)
pub(crate) fn line_padding(
    doc: &Doc,
    parts: &[StringPart],
    dostop: i32,
) -> (Option<Vec<i32>>, usize) {
    let pos = part_positions(parts);
    let returns: Vec<i32> = parts
        .iter()
        .zip(pos.iter())
        .filter(|(p, _)| matches!(p, StringPart::Return(_)))
        .map(|(_, &q)| q)
        .collect();
    let line = if dostop > 0 {
        returns.iter().filter(|&&q| q < dostop).count()
    } else {
        returns.len()
    };
    if returns.is_empty() || returns.len() > 4096 {
        return (None, line);
    }
    let full = rxc_text::ulength_parts(doc, parts);
    let mut widths: Vec<i32> = returns
        .iter()
        .map(|&q| {
            if q <= 0 {
                0
            } else {
                rxc_text::ulength_parts_stop(doc, parts, q).width as i32
            }
        })
        .collect();
    widths.push(full.width as i32);
    // ULength stops measuring at a stop position, so a line's width is the
    // `width` reached just before its line break.
    let pad = widths.into_iter().map(|w| full.maxwidth - w).collect();
    (Some(pad), line)
}

/// The padding of `line` for the label's justification (`JUSTIFYRIGHT`: all of it,
/// `TEXTCENTERED`: half).
pub(crate) fn justify_padding(anchor: u16, pad: &Option<Vec<i32>>, line: usize) -> i32 {
    let p = pad.as_ref().and_then(|v| v.get(line)).copied().unwrap_or(0);
    if anchor & JUSTIFYRIGHT != 0 {
        p
    } else if anchor & TEXTCENTERED != 0 {
        (0.5 * p as f32) as i32
    } else {
        0
    }
}

impl Engine {
    /// The text cursor of the edited label at text position `tpos`, as the line
    /// `UDrawTextLine` draws (bottom and top, in user coordinates of the current
    /// object).
    // Ported from xcircuit src/functions.c (UDrawTextLine)
    pub(crate) fn text_cursor_line(
        &mut self,
        tpos: i32,
        eval: &mut dyn ExprEval,
    ) -> Option<[Point; 2]> {
        let es = self.edit_string()?;
        let l = es.label.clone();
        let flat: Vec<StringPart> = es.slots(eval).into_iter().map(|s| s.1).collect();
        // The window matrix (y up) times the label's placement.
        let mut m = rxc_geom::Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 0.0,
            e: -1.0,
            f: 0.0,
        };
        m.pre_mult(l.position, l.scale, l.rotation);
        let anchor = flipadjust(l.anchor, &mut m);
        let full = rxc_text::ulength_parts(&self.doc, &flat);
        let maxwidth = full.maxwidth;
        let xbase = full.base as i32;
        let stop = rxc_text::ulength_parts_stop(&self.doc, &flat, tpos);
        let (pad, line) = line_padding(&self.doc, &flat, tpos);
        let mut x = if anchor & NOTLEFT != 0 {
            if anchor & RIGHT != 0 {
                -maxwidth
            } else {
                -(maxwidth >> 1)
            }
        } else {
            0
        } + stop.width as i32;
        x += justify_padding(anchor, &pad, line);
        let ascent = stop.ascent as i32;
        let y0 = if anchor & NOTBOTTOM != 0 {
            if anchor & TOP != 0 {
                -ascent
            } else {
                -(ascent + xbase) / 2
            }
        } else {
            -xbase
        } + stop.base as i32
            - 3;
        let s = |v: i32| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
        let mut p0 = Point::new(s(x), s(y0));
        let mut p1 = Point::new(s(x), s(y0 + TEXTHEIGHT + 6));
        if l.pin != 0 {
            rxc_text::bbox::pinadjust(anchor, &mut p0, 1);
            rxc_text::bbox::pinadjust(anchor, &mut p1, 1);
        }
        let u = |p: Point| {
            let w = m.transform(p);
            Point::new(w.x, w.y.wrapping_neg())
        };
        Some([u(p0), u(p1)])
    }
}

/// `flipadjust`: the anchoring of a flip-invariant label drawn through `m`, and `m`
/// changed to draw it unflipped (`UPreScaleCTM`).
// Ported from xcircuit src/functions.c (flipadjust, UPreScaleCTM)
fn flipadjust(anchor: u16, m: &mut rxc_geom::Matrix) -> u16 {
    const EPS: f64 = 1e-9;
    let x_flipped = |m: &rxc_geom::Matrix| {
        let a = m.a as f64;
        a < -EPS || (a < EPS && a > -EPS && (m.d * m.b) < 0.0)
    };
    let mut tmp = anchor & !FLIPINV;
    if anchor & FLIPINV != 0 {
        if x_flipped(m) && (tmp & (RIGHT | NOTLEFT)) != NOTLEFT {
            tmp ^= RIGHT | NOTLEFT;
        }
        if m.e as f64 > EPS && (tmp & (TOP | NOTBOTTOM)) != NOTBOTTOM {
            tmp ^= TOP | NOTBOTTOM;
        }
        if x_flipped(m) {
            m.a = -m.a;
            m.d = -m.d;
        }
        if m.e as f64 > EPS {
            m.e = -m.e;
            m.b = -m.b;
        }
    }
    tmp
}

/// `ULength` with `tbreak`: the text position closest to `tbreak` (label coordinates).
// Ported from xcircuit src/text.c (ULength: tbreak)
fn tbreak_position(
    doc: &Doc,
    parts: &[StringPart],
    anchor: u16,
    pad: &Option<Vec<i32>>,
    tbreak0: Point,
    slen: i32,
) -> i32 {
    let mut line = 0usize;
    let adjust = |x: f32, line: usize| x - justify_padding(anchor, pad, line) as f32;
    let mut tbx = adjust(tbreak0.x as f32, line);
    let tby = tbreak0.y as i32;
    let (mut natscale, oldscale) = (1.0f32, 1.0f32);
    let mut strscale = natscale;
    let mut locscale = 1.0f32;
    let mut xtotal = 0.5f32;
    let mut lasttotal = xtotal;
    let mut ykern = 0.0f32;
    let mut base = 0i32;
    let mut font: Option<usize> = None;
    let mut tabstops: Vec<f32> = Vec::new();
    let (mut locpos, mut lastpos) = (0i32, 0i32);
    let mut dobreak = false;
    for p in parts {
        match p {
            StringPart::Superscript => {
                natscale = (natscale as f64 * rxc_text::SUBSCALE_D) as f32;
                strscale = natscale;
                ykern += TEXTHEIGHT as f32 * natscale;
            }
            StringPart::Subscript => {
                natscale = (natscale as f64 * rxc_text::SUBSCALE_D) as f32;
                strscale = natscale;
                ykern -= TEXTHEIGHT as f32 * natscale / 2.0;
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
                base -= BASELINE;
                xtotal = 0.5;
                line += 1;
                tbx = adjust(tbreak0.x as f32, line);
            }
            StringPart::HalfSpace | StringPart::QtrSpace => {
                if let Some(f) = font {
                    let (adv, _, _) = rxc_text::glyph_metrics(doc, f, b' ');
                    let div = if matches!(p, StringPart::HalfSpace) {
                        2.0
                    } else {
                        4.0
                    };
                    xtotal += (adv * locscale as f64 * strscale as f64 / div) as f32;
                }
            }
            StringPart::TabBackward => {
                if let Some(t) = tabstops.iter().rev().find(|t| **t < xtotal) {
                    xtotal = *t;
                }
            }
            StringPart::TabForward => {
                if let Some(t) = tabstops.iter().find(|t| **t > xtotal) {
                    xtotal = *t;
                }
            }
            StringPart::TabStop => tabstops.push(xtotal.trunc()),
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
                for &c in t.iter().take(1 << 16) {
                    locpos += 1;
                    let (adv, _, _) = rxc_text::glyph_metrics(doc, f, c);
                    xtotal += adv as f32 * locscale * strscale;
                    if xtotal > tbx && base <= tby {
                        dobreak = true;
                        break;
                    }
                    lasttotal = xtotal;
                    lastpos = locpos;
                }
            }
            _ => {}
        }
        if !matches!(p, StringPart::Text(_)) {
            locpos += 1;
        }
        if dobreak {
            break;
        }
    }
    if (tbx - lasttotal) < (xtotal - tbx) {
        locpos = lastpos + 1;
    }
    locpos.clamp(1, slen.max(1))
}
