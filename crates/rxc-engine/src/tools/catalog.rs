// SPDX-License-Identifier: MIT
// Ported from xcircuit src/libraries.c (catalog_op, catmove, copycat, catdelete, cathide, catvirtualcopy, finddepend, libmoveobject, linkedlistinsertafter, changecat) and src/events.c (functiondispatch: XCF_Library_*)
//! The catalog modes on a library page (`CATALOG_MODE`, `CATMOVE_MODE`): picking
//! objects, moving them within the library or to another library, duplicating,
//! deleting, hiding and virtual copies.
//!
//! A library page's parts are composed from the library's instance list
//! ([`Engine::compose_library`]); every operation changes the library (its object list
//! and instance list) and composes the page again. Each operation is one undo step;
//! a cancelled move changes nothing.

use super::CATMOVE_MODE;
use crate::{Engine, InstRef, Undo, CATALOG_MODE};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// A library move in progress: the source library and its instance-list entries.
#[derive(Clone, Debug, Default)]
pub(crate) struct CatMove {
    lib: usize,
    insts: Vec<usize>,
}

impl Engine {
    /// The library whose page is the current object.
    pub fn current_library(&mut self) -> Option<usize> {
        if let InstRef::LibPage(l) = self.top {
            return Some(l);
        }
        let o = self.top_obj()?;
        self.is_library(o)
    }

    /// The instance-list index of part `part` of the page of library `lib`.
    fn lib_entry(&mut self, lib: usize, part: usize) -> Option<usize> {
        let page = self.doc.libs.get(lib)?.page?;
        let h = self.handle_of(page, part)?;
        let n = self.doc.libs.get(lib)?.instlist.len();
        (0..n).find(|&k| self.inst_handle(InstRef::Lib { lib, idx: k }) == h)
    }

    /// The part of the current library page whose object area contains `p`
    /// (`catalog_op`: a range of at least 100 around the instance center).
    fn catalog_pick(&mut self, p: Point) -> Option<usize> {
        let obj = self.top_obj()?;
        let o = self.doc.obj(obj)?;
        for (k, e) in o.parts.iter().enumerate() {
            let Kind::Instance(x) = &e.kind else { continue };
            let b = x.bbox;
            let cx = x.position.x as i32 + b.lowerleft.x as i32 + (b.width as i32 >> 1);
            let cy = x.position.y as i32 + b.lowerleft.y as i32 + (b.height as i32 >> 1);
            let rx = if b.width > 200 {
                b.width as i32 >> 1
            } else {
                100
            };
            let ry = if b.height > 200 {
                b.height as i32 >> 1
            } else {
                100
            };
            let (px, py) = (p.x as i32, p.y as i32);
            if px > cx - rx && px < cx + rx && py < cy + ry && py > cy - ry {
                return Some(k);
            }
        }
        None
    }

    /// `catalog_op(XCF_Select)`: add the object at `p` to the selection.
    // Ported from xcircuit src/libraries.c (catalog_op)
    pub fn catalog_select(&mut self, p: Point) -> bool {
        if self.current_library().is_none() {
            return false;
        }
        match self.catalog_pick(p) {
            Some(k) => {
                if !self.sel.contains(&k) {
                    self.sel.push(k);
                }
                true
            }
            None => false,
        }
    }

    /// The library objects of the selection on the current library page, with their
    /// instance-list entries.
    fn catalog_selection(&mut self) -> Vec<(usize, Instance)> {
        let Some(lib) = self.current_library() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for k in self.sel.clone() {
            let Some(idx) = self.lib_entry(lib, k) else {
                continue;
            };
            if let Some((i, _)) = self.doc.libs.get(lib).and_then(|l| l.instlist.get(idx)) {
                out.push((idx, i.clone()));
            }
        }
        out
    }

    /// `finddepend`: the object that uses `obj` (2: a library object, 1: a page).
    // Ported from xcircuit src/libraries.c (finddepend)
    pub fn finddepend(&self, obj: ObjId) -> Option<(u8, ObjId)> {
        let uses = |o: ObjId| {
            self.doc.obj(o).is_some_and(|ob| {
                ob.parts
                    .iter()
                    .any(|e| matches!(&e.kind, Kind::Instance(x) if x.thisobject == obj))
            })
        };
        for l in &self.doc.libs {
            if let Some(&o) = l.objects.iter().find(|&&o| uses(o)) {
                return Some((2, o));
            }
        }
        for p in &self.doc.pages {
            if let Some(o) = p.object() {
                if uses(o) {
                    return Some((1, o));
                }
            }
        }
        None
    }

    /// `copycat` ("Library Duplicate"): copy the selected library objects (named
    /// `_<name>`, without their symbol/schematic link) into the current library (or
    /// the user library) and show that library.
    // Ported from xcircuit src/libraries.c (copycat)
    pub fn copycat(&mut self, ev: &mut dyn ExprEval) -> bool {
        let sel = self.catalog_selection();
        if sel.is_empty() {
            return false;
        }
        let user = self.doc.libs.len().saturating_sub(1);
        let lib = self.current_library().unwrap_or(user);
        for (_, inst) in sel {
            let Some(old) = self.doc.obj(inst.thisobject).cloned() else {
                continue;
            };
            let name = match old.name.find("::") {
                None => format!("_{}", old.name),
                Some(p) => format!(
                    "{}_{}",
                    old.name.get(..p + 2).unwrap_or(""),
                    old.name.get(p + 2..).unwrap_or("")
                ),
            };
            let mut o = old.clone();
            o.name = name;
            o.symschem = None;
            o.hidden = false;
            o.valid = false;
            o.traversed = false;
            o.changes = 0;
            // the C copy prepends each parameter: the list comes out reversed
            o.params.reverse();
            let id = self.doc.add_object(o);
            rxc_format::reader::checkname(&mut self.doc, id);
            let mut ni = crate::library::page_instance(id);
            ni.style = inst.style;
            rxc_text::bbox::calcbboxinst(&mut self.doc, &mut ni, ev);
            if let Some(l) = self.doc.libs.get_mut(lib) {
                l.objects.push(id);
                l.instlist.push((ni, false));
            }
        }
        self.unselect_all();
        self.compose_library(lib, ev);
        if self.current_library() != Some(lib) {
            self.library_goto(lib, ev);
        }
        true
    }

    /// `catdelete` ("Library Delete"): remove the selected virtual instances, and the
    /// selected objects nothing depends on, from the current library.
    // Ported from xcircuit src/libraries.c (catdelete)
    pub fn catdelete(&mut self, ev: &mut dyn ExprEval) -> bool {
        let Some(lib) = self.current_library() else {
            return false;
        };
        let mut sel = self.catalog_selection();
        // highest index first, so the remaining indices stay valid
        sel.sort_by_key(|x| std::cmp::Reverse(x.0));
        let mut changed = false;
        for (idx, inst) in sel {
            let virt = self
                .doc
                .libs
                .get(lib)
                .and_then(|l| l.instlist.get(idx))
                .is_some_and(|(_, v)| *v);
            if virt {
                if let Some(l) = self.doc.libs.get_mut(lib) {
                    if idx < l.instlist.len() {
                        l.instlist.remove(idx);
                        changed = true;
                    }
                }
                continue;
            }
            let obj = inst.thisobject;
            if let Some((_, by)) = self.finddepend(obj) {
                let n = self.doc.name(by).to_string();
                self.wprintf(format!("Cannot delete: dependency in \"{n}\""));
                continue;
            }
            if let Some(l) = self.doc.libs.get_mut(lib) {
                l.objects.retain(|&o| o != obj);
                l.instlist.retain(|(i, _)| i.thisobject != obj);
            }
            if let Some(o) = self.doc.obj_mut(obj) {
                o.destroyed = true;
                o.parts.clear();
            }
            changed = true;
        }
        self.unselect_all();
        self.compose_library(lib, ev);
        changed
    }

    /// `cathide` ("Library Hide"): hide the selected objects that other objects use.
    // Ported from xcircuit src/libraries.c (cathide)
    pub fn cathide(&mut self, ev: &mut dyn ExprEval) -> bool {
        let sel = self.catalog_selection();
        let mut changed = false;
        for (_, inst) in sel {
            if self.finddepend(inst.thisobject).is_none() {
                self.wprintf("Cannot hide: no dependencies");
            } else if let Some(o) = self.doc.obj_mut(inst.thisobject) {
                o.hidden = true;
                changed = true;
            }
        }
        self.unselect_all();
        if let Some(lib) = self.current_library() {
            self.compose_library(lib, ev);
        }
        changed
    }

    /// `catvirtualcopy` ("Library Virtual Copy"): add a virtual instance of each
    /// selected object (with the instance's parameters) to the current library.
    // Ported from xcircuit src/libraries.c (catvirtualcopy)
    pub fn catvirtualcopy(&mut self, ev: &mut dyn ExprEval) -> bool {
        let Some(lib) = self.current_library() else {
            return false;
        };
        let sel = self.catalog_selection();
        if sel.is_empty() {
            return false;
        }
        for (_, inst) in sel {
            if let Some(l) = self.doc.libs.get_mut(lib) {
                l.instlist.push((inst, true));
            }
        }
        self.unselect_all();
        self.compose_library(lib, ev);
        true
    }

    /// A catalog function: select the object at `p` (as `catalog_op(XCF_Select)`), then
    /// run `f` as one undo step.
    pub(crate) fn catalog_function(
        &mut self,
        label: &str,
        p: Point,
        eval: &mut dyn ExprEval,
        f: fn(&mut Engine, &mut dyn ExprEval) -> bool,
    ) -> bool {
        if self.current_library().is_none() {
            return false;
        }
        self.catalog_select(p);
        if self.sel.is_empty() {
            return false;
        }
        self.atomic(label, Undo::Record, |e| Ok(f(e, eval)))
            .unwrap_or(false)
    }

    /// "Library Move" / "Move" in the catalog: drag the selected objects
    /// (`CATMOVE_MODE`); the release puts them where they are dropped in the library
    /// order, or into the library shown then ([`Engine::catmove`]).
    pub(crate) fn start_catmove(&mut self, p: Point) -> bool {
        let Some(lib) = self.current_library() else {
            return false;
        };
        if self.sel.is_empty() {
            self.catalog_select(p);
        }
        let insts: Vec<usize> = self.catalog_selection().into_iter().map(|s| s.0).collect();
        if insts.is_empty() {
            return false;
        }
        self.tool.catmove = Some(CatMove { lib, insts });
        self.save = self.snap(p);
        self.tool.origin = self.save;
        self.eventmode = CATMOVE_MODE;
        true
    }

    /// Pointer motion in `CATMOVE_MODE`: the selected objects follow the pointer on
    /// their library page.
    pub(crate) fn catdrag(&mut self, p: Point) {
        let u = self.snap(p);
        let (dx, dy) = (u.x.wrapping_sub(self.save.x), u.y.wrapping_sub(self.save.y));
        if dx == 0 && dy == 0 {
            return;
        }
        self.save = u;
        let src = self.tool.catmove.as_ref().map(|c| c.lib);
        if src.is_some() && src == self.current_library() {
            self.move_selection(dx, dy);
        }
    }

    /// Finish (`catmove`) or cancel a catalog move.
    // Ported from xcircuit src/events.c (finish_op: CATMOVE_MODE) and src/libraries.c (catmove)
    pub(crate) fn finish_catmove(&mut self, cancel: bool, p: Point, eval: &mut dyn ExprEval) {
        let Some(cm) = self.tool.catmove.take() else {
            self.eventmode = CATALOG_MODE;
            return;
        };
        // the page shows the library again as it is (undoing the drag)
        self.compose_library(cm.lib, eval);
        self.eventmode = CATALOG_MODE;
        if cancel {
            self.unselect_all();
            return;
        }
        let at = self.snap(p);
        let _ = self.atomic("Library Move", Undo::Record, |e| {
            e.catmove(&cm, at, eval);
            Ok(())
        });
        self.unselect_all();
    }

    /// `catmove`: insert the moved instance-list entries after the entry left of `at`
    /// (same library), or move their objects to the current library.
    // Ported from xcircuit src/libraries.c (catmove, linkedlistinsertafter, libmoveobject)
    fn catmove(&mut self, cm: &CatMove, at: Point, eval: &mut dyn ExprEval) {
        let Some(i) = self.current_library() else {
            return;
        };
        let moved: Vec<Instance> = cm
            .insts
            .iter()
            .filter_map(|&k| self.doc.libs.get(cm.lib).and_then(|l| l.instlist.get(k)))
            .map(|(x, _)| x.clone())
            .collect();
        // The page instances (with bounding boxes) of this library, by list entry.
        let page = self.doc.libs.get(i).and_then(|l| l.page);
        let n = self.doc.libs.get(i).map(|l| l.instlist.len()).unwrap_or(0);
        let mut centers: Vec<Option<(i32, i32, i32)>> = vec![None; n];
        if let Some(pg) = page {
            let np = self.doc.obj(pg).map(|o| o.parts.len()).unwrap_or(0);
            for part in 0..np {
                let Some(Kind::Instance(x)) = self
                    .doc
                    .obj(pg)
                    .and_then(|o| o.parts.get(part))
                    .map(|e| e.kind.clone())
                else {
                    continue;
                };
                if let Some(idx) = self.lib_entry(i, part) {
                    let b = x.bbox;
                    let cx = x.position.x as i32 + b.lowerleft.x as i32 + (b.width as i32 >> 1);
                    let cy = x.position.y as i32 + b.lowerleft.y as i32 + (b.height as i32 >> 1);
                    let ry = if b.height > 200 {
                        b.height as i32 >> 1
                    } else {
                        100
                    };
                    if let Some(c) = centers.get_mut(idx) {
                        *c = Some((cx, cy, ry));
                    }
                }
            }
        }
        let same = cm.lib == i;
        let mut s2: i64 = -1;
        let mut broke = false;
        for (j, c) in centers.iter().enumerate() {
            if same && cm.insts.contains(&j) {
                continue; // ignore the items being moved
            }
            let Some((cx, cy, ry)) = *c else { continue };
            if (at.y as i32) < cy + ry && (at.y as i32) > cy - ry {
                s2 = j as i64 - 1;
                if (at.x as i32) < cx {
                    broke = true;
                    break;
                }
                s2 = j as i64;
            }
        }
        if s2 == -1 && !broke {
            let b = page
                .and_then(|pg| self.doc.obj(pg))
                .map(|o| o.bbox)
                .unwrap_or_default();
            if (at.y as i32) < b.lowerleft.y as i32 {
                s2 = n as i64 - 1;
            } else if (at.y as i32) <= b.lowerleft.y as i32 + b.height as i32 {
                self.wprintf("Could not find appropriate place to insert object");
                return;
            }
        }
        let mut other = None;
        if same {
            // the anchor entry (by identity: its index changes while moving)
            let Some(list) = self.doc.libs.get_mut(i).map(|l| &mut l.instlist) else {
                return;
            };
            let mut tagged: Vec<(usize, (Instance, bool))> =
                std::mem::take(list).into_iter().enumerate().collect();
            let anchor = usize::try_from(s2).ok();
            for &m in &cm.insts {
                let Some(s1) = tagged.iter().position(|t| t.0 == m) else {
                    continue;
                };
                let o2 = anchor.and_then(|a| tagged.iter().position(|t| t.0 == a));
                // linkedlistinsertafter(s1, o2)
                if o2 == Some(s1) || o2.map(|o| o + 1) == Some(s1) || (o2.is_none() && s1 == 0) {
                    continue;
                }
                let item = tagged.remove(s1);
                match anchor.and_then(|a| tagged.iter().position(|t| t.0 == a)) {
                    None => tagged.insert(0, item),
                    Some(o) => tagged.insert(o + 1, item),
                }
            }
            if let Some(list) = self.doc.libs.get_mut(i).map(|l| &mut l.instlist) {
                *list = tagged.into_iter().map(|t| t.1).collect();
            }
        } else {
            for x in &moved {
                if let Some(src) = self.libmoveobject(x.thisobject, i) {
                    other = Some(src);
                }
            }
        }
        self.unselect_all();
        self.compose_library(i, eval);
        if let Some(j) = other.filter(|&j| j != i) {
            self.compose_library(j, eval);
        }
    }

    /// `libmoveobject`: move `obj` and its instances from its library to `target`;
    /// returns the source library.
    // Ported from xcircuit src/libraries.c (libmoveobject)
    fn libmoveobject(&mut self, obj: ObjId, target: usize) -> Option<usize> {
        let src = self
            .doc
            .libs
            .iter()
            .position(|l| l.objects.contains(&obj))?;
        if src == target || target >= self.doc.libs.len() {
            return Some(src);
        }
        let mut insts = Vec::new();
        if let Some(l) = self.doc.libs.get_mut(src) {
            l.objects.retain(|&o| o != obj);
            let (mv, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut l.instlist)
                .into_iter()
                .partition(|(i, _)| i.thisobject == obj);
            l.instlist = keep;
            insts = mv;
        }
        if let Some(l) = self.doc.libs.get_mut(target) {
            l.objects.push(obj);
            l.instlist.extend(insts);
        }
        Some(src)
    }

    /// `changecat` ("Next Library"): show the next library.
    // Ported from xcircuit src/libraries.c (changecat)
    pub fn changecat(&mut self, ev: &mut dyn ExprEval) -> bool {
        let n = self.doc.libs.len();
        if n == 0 {
            return false;
        }
        let j = match self.current_library() {
            None => {
                if self.eventmode != CATMOVE_MODE {
                    self.eventmode = CATALOG_MODE;
                }
                0
            }
            Some(i) => {
                let j = (i + 1) % n;
                if j == i {
                    self.wprintf("This is the only library.");
                    return false;
                }
                j
            }
        };
        // In CATMOVE_MODE the moved objects are carried along (`delete_for_xfer`):
        // they are dropped on the new library by the release.
        self.library_goto(j, ev);
        true
    }
}
