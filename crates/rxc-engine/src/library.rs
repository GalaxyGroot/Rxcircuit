// SPDX-License-Identifier: MIT
// Ported from xcircuit src/libraries.c (composelib, findhelvetica, startcatalog)
//! Library pages: `library goto` and `library compose`.
//!
//! The parts of a library page are the library's (non-hidden) instances, each followed
//! by a label with the object name, laid out as `composelib` does. The instance parts
//! carry the handles of the library instances (`library handle`), so the instance
//! handles name elements of the library page while it is the current object, as in
//! XCircuit (where the library page holds the very same instances).

use crate::{Engine, Handle, InstRef, CATALOG_MODE};
use rxc_model::params::{ExprEval, ParamCtx};
use rxc_model::*;

/// The instance of a library page (`libtop`): at the origin, unscaled.
pub fn page_instance(obj: ObjId) -> Instance {
    Instance {
        style: LINE_INVARIANT,
        position: Point::new(0, 0),
        rotation: 0.0,
        scale: 1.0,
        thisobject: obj,
        params: Vec::new(),
        bbox: BBox::default(),
        schembbox: None,
    }
}

/// `OFFBUTTONCOLOR` (names of virtual instances).
const OFFBUTTONCOLOR: i32 = 9;

impl Engine {
    /// `findhelvetica`
    fn findhelvetica(&self) -> Option<usize> {
        let f = &self.doc.fonts;
        f.iter()
            .position(|x| x.psname == "Helvetica")
            .or_else(|| f.iter().position(|x| x.family == "Helvetica"))
            .or_else(|| f.iter().position(|x| x.family != "Symbol"))
    }

    /// The page object of library `lib`, created on first use.
    fn library_page(&mut self, lib: usize) -> Option<ObjId> {
        let l = self.doc.libs.get(lib)?;
        if let Some(p) = l.page {
            return Some(p);
        }
        let name = l.name.clone();
        let id = self.doc.add_object(Object::new(&name));
        if let Some(l) = self.doc.libs.get_mut(lib) {
            l.page = Some(id);
        }
        Some(id)
    }

    /// `composelib(LIBRARY + lib)`: rebuild the page of library `lib`.
    pub fn compose_library(&mut self, lib: usize, ev: &mut dyn ExprEval) {
        let Some(page) = self.library_page(lib) else {
            return;
        };
        let insts: Vec<(usize, Instance, bool)> = self
            .doc
            .libs
            .get(lib)
            .map(|l| {
                l.instlist
                    .iter()
                    .enumerate()
                    .map(|(k, (i, v))| (k, i.clone(), *v))
                    .collect()
            })
            .unwrap_or_default();
        let fval = self.findhelvetica();
        let bbox_of = |e: &mut Engine, i: &Instance, ev: &mut dyn ExprEval| {
            let mut inst = i.clone();
            inst.position = Point::new(0, 0);
            rxc_text::bbox::calcbboxinst(&mut e.doc, &mut inst, ev);
            let mut x = rxc_geom::Extents::empty();
            x.add_all(&rxc_text::bbox::objinstbbox(&inst, 0));
            (inst, x)
        };
        // Ported from xcircuit src/libraries.c (composelib): the row width is
        // sqrt(total object area / window area) * window width. The batch-mode window has
        // no size: the target width is (int)NaN, so every object after the first starts a
        // new row.
        let targetwidth = match self.window_size {
            Some((ww, wh)) if ww.is_finite() && wh.is_finite() && ww >= 1.0 && wh >= 1.0 => {
                let mut totalarea = 0f64;
                for (_, inst, _) in &insts {
                    if self.doc.obj(inst.thisobject).is_none_or(|o| o.hidden) {
                        continue;
                    }
                    let (_, x) = bbox_of(self, inst, ev);
                    let w = (i32::from(x.urx) - i32::from(x.llx) + 30).max(200);
                    let h = (i32::from(x.ury) - i32::from(x.lly) + 30).max(220);
                    totalarea += f64::from(w) * f64::from(h);
                }
                let scale = totalarea / (ww * wh);
                let t = scale.sqrt() * ww;
                if t.is_finite() {
                    t.clamp(0.0, f64::from(i32::MAX)) as i32
                } else {
                    i32::MIN
                }
            }
            _ => i32::MIN,
        };
        let mut parts: Vec<Shared<Element>> = Vec::new();
        let mut ids: Vec<Option<Handle>> = Vec::new();
        let (mut xpos, mut ypos, mut nypos) = (0i32, 0i32, 220i32);
        for (k, inst, virt) in insts {
            if self.doc.obj(inst.thisobject).is_none_or(|o| o.hidden) {
                continue;
            }
            let (mut drawinst, x) = bbox_of(self, &inst, ev);
            let (llx, lly, urx, ury) = (
                i32::from(x.llx),
                i32::from(x.lly),
                i32::from(x.urx),
                i32::from(x.ury),
            );
            let xcenter = (llx + urx) >> 1;
            let mut width = urx - llx + 30;
            let height = ury - lly;
            let mut name_label = None;
            if let Some(f) = fval {
                let oname = self.doc.name(inst.thisobject).to_string();
                let l = Label {
                    position: Point::new(0, 0),
                    rotation: 0.0,
                    scale: 0.75,
                    anchor: TOP | NOTBOTTOM | NOTLEFT,
                    pin: 0,
                    string: vec![
                        StringPart::Font(f as i32),
                        StringPart::Text(oname.into_bytes()),
                    ],
                };
                let op = self
                    .doc
                    .obj(inst.thisobject)
                    .map(|o| o.params.clone())
                    .unwrap_or_default();
                let ctx = ParamCtx {
                    objparams: &op,
                    inst: Some(&drawinst),
                };
                let ext = rxc_text::ulength(&self.doc, &l, &ctx, ev);
                let tw = i32::from(ext.width) + 5;
                if tw > width {
                    width = tw;
                }
                name_label = Some(l);
            }
            if width < 200 {
                width = 200;
            }
            let mut nxpos = xpos + width;
            if nxpos > targetwidth && xpos > 0 {
                nxpos -= xpos;
                xpos = 0;
                ypos -= nypos;
                nypos = 200;
            }
            if height > nypos - 50 {
                nypos = height + 50;
            }
            let mut py = ypos - (height + lly);
            if height <= 170 {
                py -= (170 - height) >> 1;
            }
            drawinst.position = Point::new((xpos + (width >> 1) - xcenter) as i16, py as i16);
            if let Some(slot) = self
                .doc
                .libs
                .get_mut(lib)
                .and_then(|l| l.instlist.get_mut(k))
            {
                slot.0.position = drawinst.position;
            }
            parts.push(Element::new(DEFAULTCOLOR, Kind::Instance(drawinst.clone())).into());
            ids.push(Some(self.inst_handle(InstRef::Lib { lib, idx: k })));
            if let Some(mut l) = name_label {
                l.position.x = (xpos + (width >> 1)) as i16;
                l.position.y = if height > 170 {
                    (i32::from(drawinst.position.y) + lly - 10) as i16
                } else {
                    (ypos - 180) as i16
                };
                let color = if virt { OFFBUTTONCOLOR } else { DEFAULTCOLOR };
                parts.push(Element::new(color, Kind::Label(l)).into());
                ids.push(None);
            }
            xpos = nxpos;
        }
        let n = parts.len();
        if let Some(o) = self.doc.obj_mut(page) {
            o.parts = parts;
        }
        let mut table = Vec::with_capacity(n);
        for h in ids {
            match h {
                Some(h) => table.push(h.0),
                None => {
                    table.push(self.next_id);
                    self.next_id += 1;
                }
            }
        }
        self.ids.insert(page, table.into());
        rxc_text::bbox::calcbboxvalues(&mut self.doc, page, ev);
    }

    /// `library goto` (`startcatalog(LIBRARY + lib)`): make the page of library `lib`
    /// the current object.
    pub fn library_goto(&mut self, lib: usize, ev: &mut dyn ExprEval) {
        if lib >= self.doc.libs.len() || self.top == InstRef::LibPage(lib) {
            return;
        }
        // ASSOC_MODE and CATMOVE_MODE are kept
        if self.eventmode != 22 && self.eventmode != 23 {
            self.eventmode = CATALOG_MODE;
        }
        let on_library = matches!(self.top, InstRef::LibPage(_))
            || self.top_obj().is_some_and(|o| self.is_library(o).is_some());
        if !on_library {
            self.stack.push(self.top);
        }
        self.compose_library(lib, ev);
        self.top = InstRef::LibPage(lib);
        self.setpage();
        self.refresh();
    }
}
