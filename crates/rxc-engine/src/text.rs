// SPDX-License-Identifier: MIT
// Ported from xcircuit src/elements.c (labeltext, textbutton, labeldefaults), src/text.c (findstringpart, splitstring, stringlength, linkstring, makesegment, deletestring), src/parameter.c (unmakeparam), src/menucalls.c (setkern)
//! Text editing on a label (`label insert`, the "Text ..." actions).
//!
//! The label being edited is the first selected element (`EDITPART`); the cursor is
//! [`Engine::textpos`], counted as in `findstringpart`: every string part is one
//! position, a text part one position per character, and position 0 is the label's
//! leading font. Positions run through the text of parameters ([`EditStr::slots`]):
//! editing inside a parameter changes its value, as in XCircuit.

use crate::{Engine, Handle, InstRef, ETEXT_MODE, NORMAL_MODE, TEXT_MODE};
use rxc_model::params::{resolve_string, ExprEval, ParamCtx};
use rxc_model::*;

/// Size limit of an edited label string (parts and characters).
const MAX_EDIT_LEN: usize = 1 << 16;

/// A key or control given to [`Engine::labeltext`].
#[derive(Clone, Debug, PartialEq)]
pub enum TextKey {
    /// A character.
    Char(u8),
    /// A string part (font, scale, color, script, space, tab, line break, margin,
    /// kern or parameter).
    Insert(StringPart),
    Delete,
    Return,
    Right,
    Left,
    Up,
    Down,
    Home,
    End,
    /// `TEXT_SPLIT`: move the text after the cursor into a new label.
    Split,
    /// `TEXT_DEL_PARAM`: replace the parameter at the cursor by its text.
    DeleteParam,
}

/// `findstringpart` on the label's own parts: (part index, offset in a text part or -1).
pub fn findstringpart(parts: &[StringPart], tpos: i32) -> Option<(usize, i32)> {
    let mut testpos = 0i32;
    for (i, p) in parts.iter().enumerate() {
        if let StringPart::Text(t) = p {
            let tl = t.len() as i32;
            if testpos + tl > tpos {
                return Some((i, tpos - testpos));
            }
            testpos += tl - 1;
        }
        if testpos >= tpos {
            return Some((i, -1));
        }
        testpos += 1;
    }
    None
}

/// `stringlength(string, TRUE, inst)` on the label's own parts.
pub fn stringlength(parts: &[StringPart]) -> i32 {
    parts
        .iter()
        .map(|p| match p {
            StringPart::Text(t) => t.len() as i32,
            _ => 1,
        })
        .sum()
}

impl Engine {
    /// The label being edited (`TOLABEL(EDITPART)`).
    fn edit_label_mut(&mut self) -> Option<&mut Label> {
        let i = *self.sel.first()?;
        match self.top_part_mut(i).map(|e| &mut e.kind) {
            Some(Kind::Label(l)) => Some(l),
            _ => None,
        }
    }

    /// `textbutton(pin, x, y)`: start a new label of pin type `pin` at the (snapped)
    /// cursor and edit it (TEXT_MODE).
    pub fn text_button(&mut self, pin: u8, ev: &mut dyn ExprEval) -> Option<Handle> {
        if self.doc.fonts.is_empty() {
            self.wprintf("Warning:  No fonts available!");
        }
        self.unselect_all();
        let obj = self.top_obj()?;
        let p = self.snap(self.cursor);
        let el = self.new_label(Vec::new(), pin, p);
        let (h, idx) = self.push_part(obj, el);
        self.sel = vec![idx];
        self.eventmode = TEXT_MODE;
        self.textpos = 1;
        self.textend = 0;
        let _ = ev;
        Some(h)
    }

    /// `edit` on a selected label (the "Edit" action): edit it (ETEXT_MODE) with the
    /// text cursor at the end of its string.
    pub fn edit_selected_label(&mut self, ev: &mut dyn ExprEval) {
        if self.sel.is_empty() {
            self.select_at_cursor(crate::ALL_TYPES, ev);
        }
        if self.sel.len() != 1 || self.sel_type(0) != LABEL {
            return;
        }
        let n = self
            .edit_label_mut()
            .map(|l| stringlength(&l.string))
            .unwrap_or(1);
        self.eventmode = ETEXT_MODE;
        if self.textend == 0 {
            self.textpos = n.max(1) as usize;
        }
    }

    /// The label being edited with the parameters its text runs through.
    pub(crate) fn edit_string(&mut self) -> Option<EditStr> {
        let i = *self.sel.first()?;
        let label = match self.top_part(i).map(|e| &e.kind) {
            Some(Kind::Label(l)) => l.clone(),
            _ => return None,
        };
        let obj = self
            .top_obj()
            .and_then(|o| self.doc.obj(o))
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let t = self.top;
        let inst = self.instance(t);
        Some(EditStr { label, obj, inst })
    }

    /// Write an edited string back: the label, the current object's parameter
    /// defaults and the current instance's parameter values.
    pub(crate) fn store_edit_string(&mut self, es: EditStr) {
        let EditStr { label, obj, inst } = es;
        if let Some(dst) = self.edit_label_mut() {
            *dst = label;
        }
        if let Some(o) = self.top_obj() {
            if let Some(ob) = self.doc.obj_mut(o) {
                if ob.params != obj {
                    ob.params = obj;
                }
            }
        }
        if let Some(ip) = inst.map(|i| i.params) {
            self.set_top_instance_params(ip);
        }
    }

    /// Replace the parameter values of the current instance (`areawin->topinstance`).
    pub(crate) fn set_top_instance_params(&mut self, params: Vec<OParam>) {
        let slot: Option<&mut Instance> = match self.top {
            InstRef::Page(p) => self
                .doc
                .pages
                .get_mut(p)
                .and_then(|pg| pg.pageinst.as_mut()),
            InstRef::Elem { parent, handle } => match self.index_of(parent, handle) {
                Some(i) => self
                    .doc
                    .obj_mut(parent)
                    .and_then(|o| o.parts.get_mut(i))
                    .and_then(|e| match &mut e.kind {
                        Kind::Instance(x) => Some(x),
                        _ => None,
                    }),
                None => None,
            },
            InstRef::Lib { lib, idx } => self
                .doc
                .libs
                .get_mut(lib)
                .and_then(|l| l.instlist.get_mut(idx))
                .map(|(i, _)| i),
            InstRef::LibPage(_) => None,
        };
        if let Some(x) = slot {
            if x.params != params {
                x.params = params;
            }
        }
    }

    /// `labeltext(key)`: edit the label being edited. Positions run through the text
    /// of parameters as in XCircuit (`findstringpart` with the current instance), so
    /// typing inside a parameter changes the parameter's value. Returns whether the key
    /// was handled (false: not in a text mode, no label, or an insertion error).
    // Ported from xcircuit src/elements.c (labeltext)
    pub fn labeltext(&mut self, key: TextKey, ev: &mut dyn ExprEval) -> bool {
        if self.eventmode != TEXT_MODE && self.eventmode != ETEXT_MODE {
            return false;
        }
        let ncolors = self.doc.colors.len() as i32;
        let nfonts = self.doc.fonts.len() as i32;
        let Some(mut es) = self.edit_string() else {
            self.wprintf("Error:  Bad label string");
            self.eventmode = NORMAL_MODE;
            return false;
        };
        let mut tp = self.textpos as i32;
        let mut te = self.textend as i32;
        let slots = es.slots(ev);
        let (curpos, locpos) = match slot_find(&slots, tp) {
            Some((i, lp)) => (Some(i), lp),
            None => (None, -1),
        };
        let loc_of = |slots: &[(PartLoc, StringPart)], i: Option<usize>| -> Option<PartLoc> {
            i.and_then(|i| slots.get(i)).map(|s| s.0.clone())
        };
        let mut r = true;
        let mut changed = false;
        match key {
            TextKey::Delete => {
                if tp > 1 {
                    if te == 0 {
                        te = tp - 1;
                    }
                    let mut strpos = tp - 1;
                    while strpos >= te {
                        let sl = es.slots(ev);
                        match slot_find(&sl, strpos) {
                            Some((i, curloc)) if curloc >= 0 => {
                                if let Some(loc) = loc_of(&sl, Some(i)) {
                                    let empty = match es.text_mut(&loc) {
                                        Some(t) => {
                                            if (curloc as usize) < t.len() {
                                                t.remove(curloc as usize);
                                            }
                                            t.is_empty()
                                        }
                                        None => false,
                                    };
                                    if empty {
                                        es.remove(&loc);
                                    }
                                }
                            }
                            Some((i, _)) => {
                                let part = sl.get(i).map(|s| &s.1);
                                if matches!(
                                    part,
                                    Some(StringPart::ParamStart(_)) | Some(StringPart::ParamEnd)
                                ) {
                                    tp += 1;
                                } else if let Some(loc) = loc_of(&sl, Some(i)) {
                                    es.remove(&loc);
                                }
                            }
                            None => self.fprintf("Error:  Unexpected NULL string part\n"),
                        }
                        tp -= 1;
                        strpos -= 1;
                    }
                    te = 0;
                    changed = true;
                }
            }
            TextKey::DeleteParam => {
                // Remove the parameter whose text starts at the cursor (`unmakeparam`).
                if tp > 1 {
                    let mut strpos = tp - 1;
                    let mut hit = slot_find(&slots, strpos);
                    if let Some((_, curloc)) = hit {
                        if curloc > 0 {
                            strpos -= curloc;
                        }
                    }
                    let is_start = |h: Option<(usize, i32)>| {
                        h.and_then(|(i, _)| slots.get(i))
                            .is_some_and(|s| matches!(s.1, StringPart::ParamStart(_)))
                    };
                    if hit.is_some() && !is_start(hit) && strpos > 0 {
                        strpos -= 1;
                        hit = slot_find(&slots, strpos);
                        strpos -= 1;
                    }
                    if is_start(hit) && strpos >= 0 {
                        if let Some(loc) = loc_of(&slots, hit.map(|h| h.0)) {
                            changed = es.unmakeparam(&loc);
                            if !changed {
                                self.wprintf("There is no parameter here.");
                            }
                        }
                    }
                }
            }
            TextKey::Return => {
                return self.text_return(es.label, ev);
            }
            TextKey::Right => {
                if curpos.is_some() {
                    tp += 1;
                }
            }
            TextKey::Left => {
                if tp > 1 {
                    tp -= 1;
                }
            }
            TextKey::Down => {
                let mut cp = curpos;
                while cp.is_some() {
                    tp += 1;
                    cp = slot_find(&slots, tp).map(|x| x.0);
                    if let Some(i) = cp {
                        if matches!(
                            slots.get(i).map(|s| &s.1),
                            Some(StringPart::Return(_)) | Some(StringPart::MarginStop(_))
                        ) {
                            break;
                        }
                    }
                }
            }
            TextKey::Up => {
                while tp > 1 {
                    tp -= 1;
                    let cp = slot_find(&slots, tp).map(|x| x.0);
                    if cp.is_some_and(|i| {
                        matches!(
                            slots.get(i).map(|s| &s.1),
                            Some(StringPart::Return(_)) | Some(StringPart::MarginStop(_))
                        )
                    }) {
                        if tp > 1 {
                            tp -= 1;
                        }
                        break;
                    }
                }
            }
            TextKey::Home => tp = 1,
            TextKey::End => tp = slot_length(&slots),
            TextKey::Split => {
                // Everything after the cursor goes into a new label.
                if tp > 1 && curpos.is_some() {
                    return self.text_split(es, tp, locpos, ev);
                }
            }
            TextKey::Insert(part) => {
                if es.label.string.len() >= MAX_EDIT_LEN {
                    return false;
                }
                let mut part = part;
                let mut lp = locpos;
                if let StringPart::MarginStop(w) = &mut part {
                    if *w <= 1 {
                        let flat: Vec<StringPart> = slots.iter().map(|s| s.1.clone()).collect();
                        let ext = rxc_text::ulength_parts_stop(&self.doc, &flat, tp);
                        *w = i32::from(ext.width);
                    }
                    // Move forward over spaces; at the end of the text, insert after it.
                    if lp > 0 {
                        if let Some(StringPart::Text(t)) =
                            curpos.and_then(|i| slots.get(i)).map(|s| &s.1)
                        {
                            while t.get(lp as usize) == Some(&b' ') {
                                lp += 1;
                            }
                            if lp as usize >= t.len() {
                                lp = 0;
                            }
                        }
                    }
                }
                let mut before = loc_of(&slots, curpos);
                if locpos > 0 {
                    before = if lp > 0 {
                        // split the text part; insert before its second half
                        before.as_ref().and_then(|l| es.split_text(l, lp as usize))
                    } else {
                        curpos.and_then(|i| slots.get(i + 1)).map(|s| s.0.clone())
                    };
                }
                let errcond = match &part {
                    StringPart::Color(c) => *c >= ncolors,
                    StringPart::Font(f) => *f >= nfonts,
                    StringPart::ParamStart(k) => es.find_param(k).is_none(),
                    _ => false,
                };
                if errcond {
                    self.wprintf("Error in insertion.  Ignoring.");
                    r = false;
                } else {
                    let is_param = matches!(part, StringPart::ParamStart(_));
                    let fixmargin = matches!(part, StringPart::MarginStop(_));
                    es.insert_before(before.as_ref(), part);
                    if fixmargin {
                        rxc_text::margin::check_margin_stop(&self.doc, &mut es.label, false);
                    }
                    if is_param {
                        // Forward the cursor to the end of the parameter.
                        let sl = es.slots(ev);
                        loop {
                            tp += 1;
                            match slot_find(&sl, tp) {
                                Some((i, _))
                                    if !matches!(
                                        sl.get(i).map(|s| &s.1),
                                        Some(StringPart::ParamEnd)
                                    ) => {}
                                _ => break,
                            }
                        }
                    }
                    tp += 1;
                }
                changed = true;
            }
            TextKey::Char(c) => {
                if slot_length(&slots) as usize >= MAX_EDIT_LEN {
                    return false;
                }
                if locpos < 0 {
                    let before = slot_find(&slots, tp - 1);
                    match before {
                        Some((bi, bl)) if bl >= 0 => {
                            let loc = loc_of(&slots, Some(bi));
                            if let Some(t) = loc.as_ref().and_then(|l| es.text_mut(l)) {
                                t.push(c);
                            }
                        }
                        _ => {
                            let loc = loc_of(&slots, curpos);
                            es.insert_before(loc.as_ref(), StringPart::Text(vec![c]));
                        }
                    }
                } else if let Some(t) = loc_of(&slots, curpos).as_ref().and_then(|l| es.text_mut(l))
                {
                    let lp = (locpos as usize).min(t.len());
                    t.insert(lp, c);
                }
                tp += 1;
                changed = true;
            }
        }
        if changed {
            rxc_text::margin::check_margin_stop(&self.doc, &mut es.label, true);
        }
        self.store_edit_string(es);
        self.textpos = tp.max(0) as usize;
        self.textend = te.max(0) as usize;
        if changed {
            self.calcbbox_top(ev);
        }
        if r || changed {
            self.textend = 0;
        }
        r
    }

    /// The TEXT_SPLIT branch of `labeltext`: the text from the cursor on becomes a
    /// new label (with the default label settings); both keep their place on the
    /// drawing.
    // Ported from xcircuit src/elements.c (labeltext: TEXT_SPLIT)
    fn text_split(&mut self, mut es: EditStr, tp: i32, locpos: i32, ev: &mut dyn ExprEval) -> bool {
        let Some(top) = self.top_obj() else {
            return false;
        };
        let t = self.top;
        let inst = self.instance(t);
        let bbox = |doc: &Doc, l: &Label, params: &[OParam], ev: &mut dyn ExprEval| {
            let ctx = ParamCtx {
                objparams: params,
                inst: inst.as_ref(),
            };
            rxc_text::bbox::labelbbox(doc, l, &ctx, ev)
        };
        let points = bbox(&self.doc, &es.label, &es.obj, ev);
        if locpos > 0 {
            let sl = es.slots(ev);
            if let Some(loc) = slot_find(&sl, tp)
                .and_then(|(i, _)| sl.get(i))
                .map(|s| s.0.clone())
            {
                es.split_text(&loc, locpos as usize);
            }
        }
        // The C program splits again at `textpos - 1`, which moves the character
        // before the cursor into the new label; the cut here is at the cursor.
        let sl = es.slots(ev);
        let Some((cut, _)) = slot_find(&sl, tp) else {
            return false;
        };
        // Only the label's own string can be cut (a cut inside a parameter would cut
        // the parameter's value).
        let Some(PartLoc::Label(k)) = sl.get(cut).map(|s| s.0.clone()) else {
            return false;
        };
        if k == 0 || k > es.label.string.len() {
            return false;
        }
        let rest: Vec<StringPart> = es.label.string.split_off(k);
        let mut el = self.new_label(Vec::new(), es.label.pin, es.label.position);
        let Kind::Label(newlabel) = &mut el.kind else {
            return false;
        };
        newlabel.string = if matches!(rest.first(), Some(StringPart::Font(_))) {
            rest
        } else {
            let f = match es.label.string.first() {
                Some(StringPart::Font(f)) => *f,
                _ => 0,
            };
            std::iter::once(StringPart::Font(f)).chain(rest).collect()
        };
        let p1 = bbox(&self.doc, &es.label, &es.obj, ev);
        let p2 = bbox(&self.doc, newlabel, &es.obj, ev);
        let d = |a: Option<&Point>, b: Option<&Point>| -> (i16, i16) {
            match (a, b) {
                (Some(a), Some(b)) => (a.x.wrapping_sub(b.x), a.y.wrapping_sub(b.y)),
                _ => (0, 0),
            }
        };
        let (dx, dy) = d(points.get(1), p1.get(1));
        es.label.position.x = es.label.position.x.wrapping_add(dx);
        es.label.position.y = es.label.position.y.wrapping_add(dy);
        let (dx, dy) = d(points.get(3), p2.get(3));
        newlabel.position.x = newlabel.position.x.wrapping_add(dx);
        newlabel.position.y = newlabel.position.y.wrapping_add(dy);
        self.store_edit_string(es);
        self.push_part(top, el);
        self.calcbbox_top(ev);
        true
    }

    /// The TEXT_RETURN branch of `labeltext`: finish editing.
    fn text_return(&mut self, l: Label, ev: &mut dyn ExprEval) -> bool {
        let hasstuff = l
            .string
            .iter()
            .any(|p| matches!(p, StringPart::ParamStart(_) | StringPart::Text(_)));
        let top = self.top_obj();
        self.eventmode = NORMAL_MODE;
        if !hasstuff {
            // empty labels are deleted
            if let (Some(o), Some(&i)) = (top, self.sel.first()) {
                self.remove_parts(o, &[i]);
            }
        } else {
            if let Some(o) = top {
                self.incr_changes(o);
            }
            self.calcbbox_top(ev);
        }
        self.unselect_all();
        true
    }

    /// `setkern` with "X,Y" text: insert a kern into the edited label.
    pub fn insert_kern(&mut self, s: &str, ev: &mut dyn ExprEval) {
        let Some((a, b)) = s.split_once(',') else {
            self.wprintf("Use notation X,Y");
            return;
        };
        let p = |t: &str| -> i16 {
            let t = t.trim_start();
            let n: String = t
                .char_indices()
                .take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+')))
                .map(|(_, c)| c)
                .collect();
            n.parse::<i64>().map(|v| v as i16).unwrap_or(0)
        };
        self.labeltext(TextKey::Insert(StringPart::Kern(p(a), p(b))), ev);
    }
}

/// A font change (`setfont`, `fontstyle`, `fontencoding`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontChange {
    /// A font by index; an index past the last font moves to the next font family
    /// ("Nextfont", value 1000).
    Family(i16),
    /// Style: 0 normal, 1 bold, 2 italic, 3 bold italic.
    Style(i16),
    /// Encoding: 0 standard, 2 ISO Latin-1.
    Encoding(i16),
}

impl Engine {
    /// `findbestfont(curfont, newfont, style, encoding)`: the font closest to the
    /// request (-1 = keep that property of `curfont`).
    // Ported from xcircuit src/menucalls.c (findbestfont)
    pub fn findbestfont(
        &mut self,
        curfont: i32,
        newfont: i16,
        style: i16,
        encoding: i16,
    ) -> Option<usize> {
        let fonts = &self.doc.fonts;
        if fonts.is_empty() {
            return None;
        }
        let cur = usize::try_from(curfont)
            .ok()
            .filter(|&c| c < fonts.len())
            .unwrap_or(0);
        let curf = fonts.get(cur)?;
        // `fontnumbers`: the first font of each family, in load order
        let mut numbers: Vec<usize> = Vec::new();
        for (i, f) in fonts.iter().enumerate() {
            if !fonts.iter().take(i).any(|g| g.family == f.family) {
                numbers.push(i);
            }
        }
        let mut newfont = newfont;
        let newfamily: String = if newfont < 0 {
            curf.family.clone()
        } else if newfont as usize >= fonts.len() {
            // move to the next font family
            let mut nf = 0usize;
            while numbers
                .get(nf)
                .and_then(|&n| fonts.get(n))
                .is_some_and(|f| f.family != curf.family)
            {
                nf += 1;
            }
            let nn = numbers.len().max(1);
            let mut newidx = (nf + 1) % nn;
            while numbers
                .get(newidx)
                .and_then(|&n| fonts.get(n))
                .is_some_and(|f| f.family == curf.family)
                && nf != newidx
            {
                newidx = (newidx + 1) % nn;
            }
            let n = numbers.get(newidx).copied().unwrap_or(0);
            newfont = n as i16;
            fonts.get(n).map(|f| f.family.clone()).unwrap_or_default()
        } else {
            fonts
                .get(newfont as usize)
                .map(|f| f.family.clone())
                .unwrap_or_default()
        };
        let newstyle = if style < 0 {
            curf.flags & 0x03
        } else {
            (style as u16) & 0x03
        };
        let newenc = if encoding < 0 {
            curf.flags & 0xf80
        } else {
            ((encoding as u16) << 7) & 0xff80
        };
        if let Some(i) = fonts.iter().position(|f| {
            f.family == newfamily && f.flags & 0x03 == newstyle && f.flags & 0xf80 == newenc
        }) {
            return Some(i);
        }
        for (i, f) in fonts.iter().enumerate() {
            let fam = f.family == newfamily;
            // (font and style requests both match the family and style)
            if newfont >= 0 || style >= 0 {
                if fam && f.flags & 0x03 == newstyle {
                    return Some(i);
                }
            } else if encoding >= 0 && f.flags & 0xf80 == newenc && fam {
                return Some(i);
            }
        }
        if newfont >= 0 {
            // As in C, the shifted encoding bits are compared with the unshifted value.
            if let Some(i) = fonts
                .iter()
                .position(|f| f.family == newfamily && (f.flags & 0xf80) >> 7 == newenc)
            {
                return Some(i);
            }
            if let Some(i) = fonts.iter().position(|f| f.family == newfamily) {
                return Some(i);
            }
        }
        if style >= 0 {
            self.wprintf(format!("Font {newfamily} not available in this style"));
        } else {
            self.wprintf(format!("Font {newfamily} not available in this encoding"));
        }
        None
    }

    /// `findcurfont(tpos)`: the last font before text position `tpos` of the edited
    /// string.
    // Ported from xcircuit src/text.c (findcurfont)
    pub fn findcurfont(&mut self, tpos: i32, ev: &mut dyn ExprEval) -> i32 {
        let Some(es) = self.edit_string() else {
            return -1;
        };
        let slots = es.slots(ev);
        let stop = slot_find(&slots, tpos).map(|x| x.0).unwrap_or(slots.len());
        let mut cfont = -1;
        for (_, p) in slots.iter().take(stop) {
            if let StringPart::Font(f) = p {
                cfont = *f;
            }
        }
        cfont
    }

    /// `setfontval` / `setfontstyle` / `setfontencoding` on the edited label (`text`),
    /// or on the default font (`!text`).
    fn set_font_value(&mut self, ch: FontChange, text: bool, ev: &mut dyn ExprEval) -> bool {
        let find = |e: &mut Engine, tc: i32| match ch {
            FontChange::Family(v) => e.findbestfont(tc, v, -1, -1),
            FontChange::Style(v) => e.findbestfont(tc, -1, v, -1),
            FontChange::Encoding(v) => e.findbestfont(tc, -1, -1, v),
        };
        let tc = if text {
            // if the last part before the cursor is a font, change it in place
            let Some(mut es) = self.edit_string() else {
                return false;
            };
            let slots = es.slots(ev);
            let tp = self.textpos as i32;
            if let Some((i, _)) = slot_find(&slots, tp - 1) {
                if let Some((loc, StringPart::Font(tc))) = slots.get(i).cloned() {
                    if let Some(nf) = find(self, tc) {
                        if let Some((v, k)) = es.list_mut(&loc) {
                            if let Some(slot) = v.get_mut(k) {
                                *slot = StringPart::Font(nf as i32);
                            }
                        }
                        self.store_edit_string(es);
                        self.calcbbox_top(ev);
                        return true;
                    }
                    return false;
                }
            }
            let at = if matches!(ch, FontChange::Encoding(_)) {
                tp - 2
            } else {
                tp
            };
            self.findcurfont(at, ev)
        } else {
            self.settings.psfont as i32
        };
        let Some(nf) = find(self, tc) else {
            return false;
        };
        let name = self
            .doc
            .fonts
            .get(nf)
            .map(|f| f.psname.clone())
            .unwrap_or_default();
        if self.eventmode == TEXT_MODE || self.eventmode == ETEXT_MODE {
            self.wprintf(format!("Font is now {name}"));
            self.labeltext(TextKey::Insert(StringPart::Font(nf as i32)), ev)
        } else {
            self.wprintf(format!("Default font is now {name}"));
            self.settings.psfont = nf;
            true
        }
    }

    /// `setfont` / `fontstyle` / `fontencoding`: in the text modes, change the font at
    /// the cursor of the edited label; otherwise change the leading font of the
    /// selected labels (or of the label at the pointer), or the default font if there
    /// are none. The caller records the undo step.
    // Ported from xcircuit src/menucalls.c (setfont, setfontval, fontstyle, setfontstyle, fontencoding, setfontencoding)
    pub fn change_font(&mut self, ch: FontChange, ev: &mut dyn ExprEval) -> bool {
        if [
            crate::CATALOG_MODE,
            crate::tools::FONTCAT_MODE,
            crate::tools::EFONTCAT_MODE,
        ]
        .contains(&self.eventmode)
        {
            return false;
        }
        if self.eventmode == TEXT_MODE || self.eventmode == ETEXT_MODE {
            return self.set_font_value(ch, true, ev);
        }
        let pre = !self.sel.is_empty();
        if !pre {
            self.checkselect(LABEL, ev);
        }
        self.textpos = 1;
        let sel = self.sel.clone();
        let labels: Vec<usize> = sel
            .into_iter()
            .filter(|&i| matches!(self.part_kind(i), Some(LABEL)))
            .collect();
        if labels.is_empty() {
            return self.set_font_value(ch, false, ev);
        }
        let saved = std::mem::take(&mut self.sel);
        for i in labels {
            // the leading font of each label (position 0 is its font)
            self.sel = vec![i];
            self.set_font_value(ch, true, ev);
        }
        self.sel = saved;
        if !pre {
            self.unselect_all();
        }
        true
    }

    fn part_kind(&mut self, i: usize) -> Option<u16> {
        self.top_part(i).map(|e| e.type_code())
    }
}

/// Where a part of the string being edited lives (see [`Engine::labeltext`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartLoc {
    /// Part `n` of the label's own string.
    Label(usize),
    /// Part `idx` of the string value of parameter `key`: the current instance's value
    /// (`instance`) or the current object's default.
    Param {
        key: String,
        instance: bool,
        idx: usize,
    },
    /// A numeric or expression parameter shown as text (its value cannot be edited as
    /// text); `n` counts its parts.
    Promoted(usize),
}

/// The label being edited, with the parameter values its text runs through (the C
/// program links them into the string with `linkstring`).
#[derive(Clone, Debug)]
pub struct EditStr {
    pub label: Label,
    /// The current object's parameters (defaults).
    pub obj: Vec<OParam>,
    /// The current instance (with its parameter values).
    pub inst: Option<Instance>,
}

/// `findstringpart` on an expanded string: (slot, offset in a text part or -1).
pub fn slot_find(slots: &[(PartLoc, StringPart)], tpos: i32) -> Option<(usize, i32)> {
    let mut testpos = 0i32;
    for (i, (_, p)) in slots.iter().enumerate() {
        if let StringPart::Text(t) = p {
            let tl = t.len() as i32;
            if testpos + tl > tpos {
                return Some((i, tpos - testpos));
            }
            testpos += tl - 1;
        }
        if testpos >= tpos {
            return Some((i, -1));
        }
        testpos += 1;
    }
    None
}

/// `stringlength(string, TRUE, inst)` on an expanded string.
pub fn slot_length(slots: &[(PartLoc, StringPart)]) -> i32 {
    slots
        .iter()
        .map(|(_, p)| match p {
            StringPart::Text(t) => t.len() as i32,
            _ => 1,
        })
        .sum()
}

impl EditStr {
    /// `find_param(topinstance, key)`: (instance value?, parameter).
    pub fn find_param(&self, key: &str) -> Option<(bool, &OParam)> {
        if let Some(i) = &self.inst {
            let p = rxc_model::params::find_param(i, &self.obj, key)?;
            let inst = i.params.iter().any(|q| std::ptr::eq(q, p));
            return Some((inst, p));
        }
        rxc_model::params::match_param(&self.obj, key).map(|p| (false, p))
    }

    /// The string as `nextstringpart` walks it: label parts, with each parameter's
    /// value (up to and including its `ParamEnd`) after its `ParamStart`.
    // Ported from xcircuit src/text.c (nextstringpart, linkstring)
    pub fn slots(&self, ev: &mut dyn ExprEval) -> Vec<(PartLoc, StringPart)> {
        let mut out = Vec::new();
        for (i, p) in self.label.string.iter().enumerate() {
            out.push((PartLoc::Label(i), p.clone()));
            let StringPart::ParamStart(key) = p else {
                continue;
            };
            let Some((inst, ops)) = self.find_param(key) else {
                if self.inst.is_none() {
                    return out; // linkstring returns NULL: the string ends
                }
                continue;
            };
            match &ops.value {
                ParamValue::String(v) => {
                    let mut ended = false;
                    for (j, q) in v.iter().enumerate() {
                        out.push((
                            PartLoc::Param {
                                key: key.clone(),
                                instance: inst,
                                idx: j,
                            },
                            q.clone(),
                        ));
                        if matches!(q, StringPart::ParamEnd) {
                            ended = true;
                            break;
                        }
                    }
                    if !ended {
                        return out;
                    }
                }
                _ => {
                    let ctx = ParamCtx {
                        objparams: &self.obj,
                        inst: self.inst.as_ref(),
                    };
                    let r = resolve_string(std::slice::from_ref(p), &ctx, false, ev);
                    let value: Vec<StringPart> = r.into_iter().skip(1).collect();
                    if !value.iter().any(|q| matches!(q, StringPart::ParamEnd)) {
                        return out;
                    }
                    for (j, q) in value.into_iter().enumerate() {
                        let end = matches!(q, StringPart::ParamEnd);
                        out.push((PartLoc::Promoted(j), q));
                        if end {
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// The part list holding `loc`, and the index in it.
    fn list_mut(&mut self, loc: &PartLoc) -> Option<(&mut Vec<StringPart>, usize)> {
        match loc {
            PartLoc::Label(i) => Some((&mut self.label.string, *i)),
            PartLoc::Param { key, instance, idx } => {
                let params = if *instance {
                    &mut self.inst.as_mut()?.params
                } else {
                    &mut self.obj
                };
                let p = params.iter_mut().find(|p| &p.key == key)?;
                match &mut p.value {
                    ParamValue::String(v) => Some((v, *idx)),
                    _ => None,
                }
            }
            PartLoc::Promoted(_) => None,
        }
    }

    /// The text of the text part at `loc`.
    pub fn text_mut(&mut self, loc: &PartLoc) -> Option<&mut Vec<u8>> {
        let (v, i) = self.list_mut(loc)?;
        match v.get_mut(i) {
            Some(StringPart::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// `makesegment`: insert `part` before the part at `before` (in the same list,
    /// so before the first part of a parameter value goes into the value), or at the
    /// end of the label.
    pub fn insert_before(&mut self, before: Option<&PartLoc>, part: StringPart) -> bool {
        match before {
            None => {
                self.label.string.push(part);
                true
            }
            Some(loc) => match self.list_mut(loc) {
                Some((v, i)) => {
                    let i = i.min(v.len());
                    v.insert(i, part);
                    true
                }
                None => false,
            },
        }
    }

    /// `deletestring`: remove the part at `loc`, merging the text parts around it.
    pub fn remove(&mut self, loc: &PartLoc) {
        let Some((v, i)) = self.list_mut(loc) else {
            return;
        };
        if i >= v.len() {
            return;
        }
        v.remove(i);
        // mergestring on the part before
        if i > 0 && i < v.len() {
            if let (Some(StringPart::Text(_)), Some(StringPart::Text(_))) = (v.get(i - 1), v.get(i))
            {
                if let StringPart::Text(b) = v.remove(i) {
                    if let Some(StringPart::Text(a)) = v.get_mut(i - 1) {
                        a.extend(b);
                    }
                }
            }
        }
    }

    /// `splitstring`: split the text part at `loc` before character `at`; returns the
    /// location of the second half.
    pub fn split_text(&mut self, loc: &PartLoc, at: usize) -> Option<PartLoc> {
        let (v, i) = self.list_mut(loc)?;
        let Some(StringPart::Text(t)) = v.get_mut(i) else {
            return None;
        };
        let at = at.min(t.len());
        let rest = t.split_off(at);
        let first = std::mem::replace(t, rest);
        v.insert(i, StringPart::Text(first));
        Some(match loc {
            PartLoc::Label(n) => PartLoc::Label(n + 1),
            PartLoc::Param { key, instance, idx } => PartLoc::Param {
                key: key.clone(),
                instance: *instance,
                idx: idx + 1,
            },
            PartLoc::Promoted(n) => PartLoc::Promoted(n + 1),
        })
    }

    /// `unmakeparam`: replace the parameter at `loc` (a `ParamStart` of the label) by a
    /// copy of its value.
    // Ported from xcircuit src/parameter.c (unmakeparam)
    pub fn unmakeparam(&mut self, loc: &PartLoc) -> bool {
        let PartLoc::Label(i) = loc else {
            return false;
        };
        let Some(StringPart::ParamStart(key)) = self.label.string.get(*i).cloned() else {
            return false;
        };
        // the instance value if there is one, else the object default
        let ops = self
            .inst
            .as_ref()
            .and_then(|x| rxc_model::params::match_param(&x.params, &key))
            .or_else(|| rxc_model::params::match_param(&self.obj, &key));
        let Some(ops) = ops else {
            return false;
        };
        let ParamValue::String(v) = &ops.value else {
            return false;
        };
        let value: Vec<StringPart> = v
            .iter()
            .take_while(|p| !matches!(p, StringPart::ParamEnd))
            .cloned()
            .collect();
        let n = value.len();
        self.label.string.splice(*i..*i + 1, value);
        // merge at both boundaries
        let merge = |s: &mut Vec<StringPart>, k: usize| {
            if k + 1 < s.len() {
                if let (Some(StringPart::Text(_)), Some(StringPart::Text(_))) =
                    (s.get(k), s.get(k + 1))
                {
                    if let StringPart::Text(b) = s.remove(k + 1) {
                        if let Some(StringPart::Text(a)) = s.get_mut(k) {
                            a.extend(b);
                        }
                    }
                }
            }
        };
        if n > 0 {
            merge(&mut self.label.string, *i + n - 1);
        }
        if *i > 0 {
            merge(&mut self.label.string, *i - 1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions() {
        let s = vec![
            StringPart::Font(0),
            StringPart::Text(b"ab".to_vec()),
            StringPart::Subscript,
            StringPart::Text(b"c".to_vec()),
        ];
        assert_eq!(findstringpart(&s, 0), Some((0, -1)));
        assert_eq!(findstringpart(&s, 1), Some((1, 0)));
        assert_eq!(findstringpart(&s, 2), Some((1, 1)));
        assert_eq!(findstringpart(&s, 3), Some((2, -1)));
        assert_eq!(findstringpart(&s, 4), Some((3, 0)));
        assert_eq!(findstringpart(&s, 5), None);
        assert_eq!(stringlength(&s), 5);
    }
}
