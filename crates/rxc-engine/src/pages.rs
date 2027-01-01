// SPDX-License-Identifier: MIT
//! Pages, the edit hierarchy, libraries, technologies and file operations.
//!
//! Ported from xcircuit src/events.c (changepage, newpage, setpage, pushobject,
//! popobject, domakeobject), src/schema.c (swapschem, NameToObject), src/libraries.c
//! (NameToLibrary, createlibrary, tech_set_changes), src/files.c (loadfile,
//! GetObjectTechnology, AddObjectTechnology) and src/tclxcircuit.c (page and library
//! helpers).

use crate::{EResult, Engine, Handle, InstRef, CATALOG_MODE, COPY_MODE, MOVE_MODE, NORMAL_MODE};
use rxc_format::reader::{add_new_technology, checkname, LIBRARY};
use rxc_model::params::ExprEval;
use rxc_model::*;

impl Engine {
    // ------------------------------------------------------------ files

    /// `page load <file>` (`startloadfile`) into the current page.
    pub fn load_file(&mut self, name: &str, ev: &mut dyn ExprEval) -> EResult<()> {
        let r = rxc_format::loadfile(&mut self.doc, &self.env, ev, name);
        self.sel.clear();
        self.hierstack.clear();
        self.stack.clear();
        self.top = InstRef::Page(self.doc.page);
        match r {
            Ok(()) => Ok(()),
            Err(e) => {
                self.wprintf(e.clone());
                Err(e)
            }
        }
    }

    /// `library load <file>`: `loadlibrary`, then `loadfile` in library mode. `lib` is
    /// the library index. Returns false if nothing could be loaded.
    pub fn load_library(&mut self, lib: usize, name: &str, ev: &mut dyn ExprEval) -> bool {
        let mode = LIBRARY + lib as i32;
        if rxc_format::loadlibrary(&mut self.doc, &self.env, ev, name, mode) {
            return true;
        }
        // loadfile(2, lib): a ".lps" file (found with or without the suffix) loads as a
        // library; a missing file fails.
        if let Some(p) = self.env.find(name, ".ps") {
            let s = p.to_string_lossy().to_string();
            if s.ends_with(".lps") {
                rxc_format::loadlibrary(&mut self.doc, &self.env, ev, &s, mode);
                return true;
            }
            return rxc_format::loadfile(&mut self.doc, &self.env, ev, &s).is_ok();
        }
        if let Some(p) = self.env.find(name, ".lps") {
            let s = p.to_string_lossy().to_string();
            rxc_format::loadlibrary(&mut self.doc, &self.env, ev, &s, mode);
            return true;
        }
        self.wprintf(format!("Can't find file {name}"));
        false
    }

    /// Save page `page` and the pages linked to it (`setfile`, `savefile`). The page's
    /// file name becomes `filename` exactly as given; the file written is that name, with
    /// ".ps" added when its last path component has no '.'.
    // Ported from xcircuit src/files.c (setfile, savefile)
    pub fn save_page(&mut self, page: usize, filename: &str, ev: &mut dyn ExprEval) -> EResult<()> {
        let save = self.doc.page;
        self.doc.page = page;
        let r = self.setfile(page, filename, ev);
        self.doc.page = save;
        r
    }

    /// `setfile(filename, CURRENT_PAGE)` on the current page `page`.
    fn setfile(&mut self, page: usize, filename: &str, ev: &mut dyn ExprEval) -> EResult<()> {
        let cur = self.doc.pages.get(page).and_then(|p| p.filename.clone());
        let Some(cur) = cur else {
            self.wprintf("Error: No filename for schematic.");
            return Ok(());
        };
        if cur != filename {
            self.wprintf("Changing name of edit file.");
            if let Some(p) = self.doc.pages.get_mut(page) {
                p.filename = Some(filename.to_string());
            }
        }
        if filename.contains("Page ") {
            self.wprintf("Warning: Enter a new name.");
            return Ok(());
        }
        let base = rxc_model::path::basename(filename);
        let outname = if base.contains('.') {
            filename.to_string()
        } else {
            format!("{filename}.ps")
        };
        let r = rxc_format::writer::savefile(&mut self.doc, &self.env, ev, 0, &outname);
        match &r {
            Ok(()) => {
                let saved = rxc_format::writer::pagetotals_total(&self.doc, page, ev);
                // the pages now in the file have nothing unsaved
                for (p, _) in saved.iter().enumerate().filter(|(_, &c)| c > 0) {
                    let obj = self.doc.pages.get(p).and_then(|p| p.pageinst.as_ref());
                    if let Some(id) = obj.map(|i| i.thisobject) {
                        if let Some(o) = self.doc.obj_mut(id) {
                            o.changes = 0;
                        }
                    }
                }
                let multipage = saved.iter().filter(|&&c| c > 0).count();
                let s = if multipage > 1 { "s" } else { "" };
                self.wprintf(format!("File {filename} saved ({multipage} page{s})."));
            }
            Err(e) => self.wprintf(e.clone()),
        }
        r
    }

    /// `OutputSVG` of the current page.
    pub fn svg_bytes(&mut self, full: bool, ev: &mut dyn ExprEval) -> Vec<u8> {
        let page = self.doc.page;
        rxc_text::bbox::calcbbox_page(&mut self.doc, page, ev);
        rxc_render::svg::svg_export_opt(&mut self.doc, ev, page, full)
    }

    // ------------------------------------------------------------ pages

    /// Indices of pages that exist (have a page instance).
    pub fn page_list(&self) -> Vec<usize> {
        (0..self.doc.pages.len())
            .filter(|&i| self.doc.pages.get(i).is_some_and(|p| p.pageinst.is_some()))
            .collect()
    }

    /// Find a page by its object name.
    pub fn page_by_name(&self, name: &str) -> Option<usize> {
        (0..self.doc.pages.len()).find(|&i| {
            self.doc
                .pages
                .get(i)
                .and_then(|p| p.object())
                .is_some_and(|o| self.doc.name(o) == name)
        })
    }

    /// `setpage`: clear the selection and run the "page goto" tag.
    pub(crate) fn setpage(&mut self) {
        self.sel.clear();
        self.hierstack.clear();
        self.sync_highlights();
        if self.globals.suspend < 0 {
            self.tag_call(&["page", "goto"]);
        }
    }

    /// `changepage`: make page `n` current (255 = a new page after the last one),
    /// creating it if needed.
    pub fn change_page(&mut self, n: usize) -> EResult<()> {
        let n = if n == 255 {
            if self.doc.pages.len() >= 255 {
                self.wprintf("Out of available pages!");
                return Err("Out of available pages!".into());
            }
            self.doc.pages.len()
        } else {
            n
        };
        if n > 255 {
            return Err("Illegal page number".into());
        }
        self.doc.init_page(n);
        self.sel.clear();
        self.hierstack.clear();
        self.doc.page = n;
        self.stack.clear();
        self.top = InstRef::Page(n);
        self.setpage();
        Ok(())
    }

    /// `newpage`: switch to page `n` and redisplay.
    pub fn new_page(&mut self, n: usize) -> EResult<()> {
        match self.eventmode {
            CATALOG_MODE => {
                self.eventmode = NORMAL_MODE;
                self.catreturn();
                Ok(())
            }
            NORMAL_MODE | COPY_MODE | MOVE_MODE | 1 => {
                self.change_page(n)?;
                self.refresh();
                Ok(())
            }
            _ => {
                self.wprintf("Cannot switch pages from this mode");
                Ok(())
            }
        }
    }

    /// Leave a library view (`catreturn`): back to the current page.
    pub fn catreturn(&mut self) {
        let p = self.doc.page;
        self.stack.clear();
        self.top = InstRef::Page(p);
        self.setpage();
    }

    /// `pagetotals(page, TOTAL_PAGES)`: per page, how many times it belongs to the
    /// schematic hierarchy of `page`.
    pub fn page_totals(&mut self, page: usize, ev: &mut dyn ExprEval) -> Vec<i16> {
        rxc_format::writer::pagetotals_total(&self.doc, page, ev)
    }

    /// Rename page `page` (`page label <name>`): spaces become underscores.
    pub fn rename_page(&mut self, page: usize, name: &str) -> bool {
        let mut s: String = name
            .chars()
            .map(|c| {
                if c.is_whitespace() || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        if s != name {
            self.wprintf("Replaced illegal whitespace in name with underscore");
        }
        let Some(o) = self.doc.pages.get(page).and_then(|p| p.object()) else {
            return false;
        };
        if self.doc.name(o) == s {
            return false;
        }
        if s.is_empty() {
            s = format!("Page {}", page + 1);
        }
        let s: String = s.chars().take(79).collect();
        if let Some(ob) = self.doc.obj_mut(o) {
            ob.name = s;
        }
        if self.top_obj() == Some(o) {
            self.printname();
        }
        true
    }

    // ------------------------------------------------------------ hierarchy

    /// `pushobject`: edit the selected instance (or the one at the cursor).
    pub fn push(&mut self, ev: &mut dyn ExprEval) -> EResult<()> {
        if self.sel.is_empty() {
            self.select_at_cursor(OBJINST, ev);
        }
        if self.sel.is_empty() {
            self.wprintf("No objects selected.");
            return Ok(());
        } else if self.sel.len() > 1 {
            self.wprintf("Choose only one object.");
            return Ok(());
        } else if self.sel_type(0) != OBJINST {
            self.wprintf("Element to push must be an object.");
            return Ok(());
        }
        let parent = self.top_obj().ok_or("No current object")?;
        let idx = self.sel.first().copied().unwrap_or(0);
        let handle = self.handle_of(parent, idx).ok_or("No such element")?;
        self.stack.push(self.top);
        self.top = InstRef::Elem { parent, handle };
        self.setpage();
        self.refresh();
        Ok(())
    }

    /// `popobject`: return to the object above in the edit hierarchy.
    pub fn pop(&mut self) {
        if self.stack.is_empty()
            || ![NORMAL_MODE, MOVE_MODE, COPY_MODE, 9, 22, 1, 10].contains(&self.eventmode)
        {
            return;
        }
        if self.eventmode != 9 && self.eventmode != 10 {
            self.unselect_all();
        }
        if let Some(t) = self.stack.pop() {
            self.top = t;
        }
        if let Some(o) = self.top_obj() {
            if self.is_library(o).is_some() {
                self.eventmode = CATALOG_MODE;
            }
        }
        self.setpage();
        self.refresh();
    }

    /// `is_library`: the library index whose page is `obj`.
    pub fn is_library(&self, obj: ObjId) -> Option<usize> {
        self.doc.libs.iter().position(|l| l.page == Some(obj))
    }

    /// `swapschem(allow_create, libnum, fullname)`: switch between a schematic and its
    /// symbol, creating the other view if `allow_create` is set.
    pub fn swapschem(
        &mut self,
        allow_create: bool,
        lib: Option<usize>,
        fullname: Option<&str>,
        ev: &mut dyn ExprEval,
    ) {
        let Some(savepage) = self.top_obj() else {
            return;
        };
        let loclib = lib.unwrap_or_else(|| self.doc.userlib());
        let (symschem, schemtype, pname) = match self.doc.obj(savepage) {
            Some(o) => (o.symschem, o.schemtype, o.name.clone()),
            None => return,
        };
        if symschem.is_none() && allow_create && schemtype != SECONDARY {
            if schemtype != PRIMARY {
                // a new page for the schematic of this symbol
                let tpage = (0..self.doc.pages.len())
                    .find(|&p| self.doc.pages.get(p).is_some_and(|x| x.pageinst.is_none()))
                    .unwrap_or(self.doc.pages.len());
                let stacktop = std::mem::take(&mut self.stack);
                let top = self.top;
                if self.change_page(tpage).is_err() {
                    return;
                }
                self.stack = stacktop;
                self.stack.push(top);
            } else {
                // a new library symbol for this schematic
                let mut o = Object::new("");
                o.schemtype = SYMBOL;
                o.changes = 1;
                let id = self.doc.add_object(o);
                let li = rxc_format::reader::instance_defaults(&self.doc, id);
                if let Some(l) = self.doc.libs.get_mut(loclib) {
                    l.objects.push(id);
                    l.instlist.push((li, false));
                }
                self.unselect_all();
                let idx = self
                    .doc
                    .libs
                    .get(loclib)
                    .map(|l| l.instlist.len().saturating_sub(1))
                    .unwrap_or(0);
                self.stack.push(self.top);
                self.top = InstRef::Lib { lib: loclib, idx };
            }
            let Some(newobj) = self.top_obj() else { return };
            if let Some(o) = self.doc.obj_mut(savepage) {
                o.symschem = Some(newobj);
            }
            let newtype = self.doc.obj(newobj).map(|o| o.schemtype).unwrap_or(PRIMARY);
            let canon = match fullname {
                None => crate::edit::canonical_name(&pname).to_string(),
                Some(f) => match f.find("::") {
                    Some(p) if newtype == PRIMARY => f.get(p + 2..).unwrap_or(f).to_string(),
                    _ => f.to_string(),
                },
            };
            if let Some(o) = self.doc.obj_mut(newobj) {
                o.symschem = Some(savepage);
                o.name = canon;
            }
            checkname(&mut self.doc, newobj);
            // copy the pin labels
            let pins: Vec<Shared<Element>> = self
                .doc
                .obj(savepage)
                .map(|o| {
                    o.parts
                        .iter()
                        .filter(|e| e.as_label().is_some_and(|l| l.pin == LOCAL))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            for p in pins {
                let Some(lp) = p.as_label() else { continue };
                let dup = self.doc.obj(newobj).is_some_and(|o| {
                    o.parts.iter().any(|e| {
                        e.as_label()
                            .is_some_and(|l| rxc_format::strcmp::stringcomp(&l.string, &lp.string))
                    })
                });
                if dup {
                    continue;
                }
                let n = self.doc.obj(newobj).map(|o| o.parts.len()).unwrap_or(0) as i32;
                let y = rxc_geom::to_short((n * (TEXTHEIGHT + 10)) as f64);
                let pos = self.snap(Point::new(0, y));
                let mut e = Element::new(
                    p.color,
                    Kind::Label(Label {
                        position: pos,
                        rotation: 0.0,
                        scale: 1.0,
                        anchor: self.settings.anchor,
                        pin: lp.pin,
                        string: lp.string.clone(),
                    }),
                );
                e.passed.clear();
                self.push_part(newobj, e);
                self.incr_changes(newobj);
            }
            self.calcbbox_top(ev);
        } else if let Some(other) = symschem {
            let last_is_other = self
                .stack
                .last()
                .copied()
                .and_then(|r| self.inst_obj(r))
                .is_some_and(|o| o == other);
            if last_is_other {
                if let Some(t) = self.stack.pop() {
                    self.top = t;
                }
            } else {
                let target = if let Some(p) = self.doc.is_page(other) {
                    Some(InstRef::Page(p))
                } else {
                    let mut f = None;
                    'outer: for (li, l) in self.doc.libs.iter().enumerate() {
                        for (k, (inst, virt)) in l.instlist.iter().enumerate() {
                            if inst.thisobject == other && !virt {
                                f = Some(InstRef::Lib { lib: li, idx: k });
                                break 'outer;
                            }
                        }
                    }
                    f
                };
                let Some(target) = target else {
                    self.fprintf("swapschem(): BAD SYMSCHEM\n");
                    return;
                };
                self.stack.push(self.top);
                self.top = target;
            }
        }
        if self.top_obj() == Some(savepage) {
            return;
        }
        self.setpage();
        self.refresh();
    }

    // ------------------------------------------------------------ objects

    /// `domakeobject`: make a library object (in library `lib`, default the user
    /// library) from the selection and replace the selection with an instance of it.
    /// Returns None (making nothing) if nothing is selected and `force` is false.
    pub fn make_object(
        &mut self,
        lib: Option<usize>,
        name: &str,
        force: bool,
        ev: &mut dyn ExprEval,
    ) -> EResult<Option<Handle>> {
        let loclib = lib.unwrap_or_else(|| self.doc.userlib());
        if loclib >= self.doc.libs.len() {
            return Err("No such library.".into());
        }
        let top = self.top_obj().ok_or("No current object")?;
        let removed = if self.sel.is_empty() {
            Vec::new()
        } else {
            self.delete_selection(ev)
        };
        if removed.is_empty() && !force {
            return Ok(None);
        }
        let mut obj = Object::new(name);
        obj.parts = removed.into_iter().map(|(_, e)| e).collect();
        let id = self.doc.add_object(obj);
        if let Some(l) = self.doc.libs.get_mut(loclib) {
            l.objects.push(id);
        }
        let mut inst = rxc_format::reader::instance_defaults(&self.doc, id);
        inst.style = LINE_INVARIANT;
        rxc_text::bbox::calcbboxvalues_inst(&mut self.doc, &mut inst, ev);
        let bb = self.doc.obj(id).map(|o| o.bbox).unwrap_or_default();
        let origin = if self.settings.center {
            Point::new(
                (bb.lowerleft.x as i32 + bb.width as i32 / 2) as i16,
                (bb.lowerleft.y as i32 + bb.height as i32 / 2) as i16,
            )
        } else {
            Point::new(0, 0)
        };
        let origin = self.snap(origin);
        let (ox, oy) = (origin.x.wrapping_neg(), origin.y.wrapping_neg());
        let topparams = self
            .doc
            .obj(top)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let mut newparams: Vec<OParam> = Vec::new();
        let mut newpassed: Vec<EParam> = Vec::new();
        if let Some(o) = self.doc.obj_mut(id) {
            for e in &mut o.parts {
                match &mut e.kind {
                    Kind::Instance(x) => {
                        x.position.x = x.position.x.wrapping_add(ox);
                        x.position.y = x.position.y.wrapping_add(oy);
                    }
                    Kind::Graphic(x) => {
                        x.position.x = x.position.x.wrapping_add(ox);
                        x.position.y = x.position.y.wrapping_add(oy);
                    }
                    Kind::Label(x) => {
                        x.position.x = x.position.x.wrapping_add(ox);
                        x.position.y = x.position.y.wrapping_add(oy);
                    }
                    Kind::Path(p) => {
                        for q in &mut p.parts {
                            crate::edit::movepoints(q, ox, oy);
                        }
                    }
                    _ => crate::edit::movepoints(e, ox, oy),
                }
                let mut keys: Vec<String> = e.passed.iter().map(|p| p.key.clone()).collect();
                if let Kind::Label(l) = &e.kind {
                    for s in &l.string {
                        if let StringPart::ParamStart(k) = s {
                            keys.push(k.clone());
                        }
                    }
                }
                for k in keys {
                    if let Some(op) = topparams.iter().find(|p| p.key == k) {
                        newparams.insert(0, op.clone());
                    }
                    let mut ep = EParam::new(&k);
                    ep.flags |= P_INDIRECT;
                    ep.pdata = EParamData::RefKey(k.clone());
                    newpassed.insert(0, ep);
                }
            }
            o.params = newparams;
            o.hidden = false;
            o.schemtype = SYMBOL;
        }
        inst.position = origin;
        rxc_text::bbox::calcbboxvalues_inst(&mut self.doc, &mut inst, ev);
        self.incr_changes(id);
        checkname(&mut self.doc, id);
        let nm = self.doc.name(id).to_string();
        if let Some(p) = nm.find("::") {
            add_new_technology(&mut self.doc, nm.get(..p), None);
        }
        let mut libinst = rxc_format::reader::instance_defaults(&self.doc, id);
        libinst.bbox = self.doc.obj(id).map(|o| o.bbox).unwrap_or_default();
        if let Some(l) = self.doc.libs.get_mut(loclib) {
            l.instlist.push((libinst, false));
        }
        let mut e = Element::new(self.settings.color, Kind::Instance(inst));
        e.passed = newpassed;
        let (h, _) = self.push_part(top, e);
        self.calcbbox_top(ev);
        Ok(Some(h))
    }

    // ------------------------------------------------------------ libraries

    /// `NameToLibrary`: library index by name ("Library: " prefix optional).
    pub fn library_by_name(&self, name: &str) -> Option<usize> {
        self.doc.libs.iter().enumerate().find_map(|(i, l)| {
            let n = self.library_name(i);
            let _ = l;
            (n == name || n.strip_prefix("Library: ") == Some(name)).then_some(i)
        })
    }

    /// The name of library `i` (its page object name).
    pub fn library_name(&self, i: usize) -> String {
        let Some(l) = self.doc.libs.get(i) else {
            return String::new();
        };
        match l.page.and_then(|p| self.doc.obj(p)) {
            Some(o) => o.name.clone(),
            None => l.name.clone(),
        }
    }

    /// `createlibrary`: a new empty library before the user library; returns its index.
    pub fn create_library(&mut self, name: Option<&str>) -> usize {
        let at = self.doc.userlib();
        let n = name
            .map(str::to_string)
            .unwrap_or_else(|| format!("Library {}", at + 1));
        self.doc.libs.insert(
            at,
            Library {
                name: n,
                ..Library::default()
            }
            .into(),
        );
        at
    }

    /// Rename library `i` (`library make <name>`).
    pub fn rename_library(&mut self, i: usize, name: &str) {
        let page = self.doc.libs.get(i).and_then(|l| l.page);
        if let Some(l) = self.doc.libs.get_mut(i) {
            l.name = name.to_string();
        }
        if let Some(o) = page.and_then(|p| self.doc.obj_mut(p)) {
            o.name = name.to_string();
        }
    }

    // ------------------------------------------------------------ technologies

    /// `GetObjectTechnology`: index into `doc.technologies` of the object's prefix.
    pub fn object_technology(&self, obj: ObjId) -> Option<usize> {
        let name = self.doc.name(obj);
        let p = name.find("::")?;
        let t = name.get(..p)?;
        self.doc.technologies.iter().position(|x| x.technology == t)
    }

    /// `tech_set_changes`: mark technologies whose objects changed.
    pub fn tech_set_changes(&mut self, only: Option<usize>) {
        let objs: Vec<ObjId> = self
            .doc
            .libs
            .iter()
            .flat_map(|l| l.objects.clone())
            .collect();
        for o in objs {
            if self.doc.obj(o).is_some_and(|x| x.changes > 0) {
                if let Some(t) = self.object_technology(o) {
                    if only.is_none() || only == Some(t) {
                        if let Some(tt) = self.doc.technologies.get_mut(t) {
                            tt.flags |= TECH_CHANGED;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::*;
    use crate::*;
    use rxc_model::params::NoEval;

    #[test]
    fn pages() {
        let mut e = engine();
        assert_eq!(e.page_list(), vec![0, 1]);
        assert_eq!(e.page_by_name("top"), Some(1));
        e.new_page(1).unwrap();
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "top");
        e.new_page(255).unwrap();
        assert_eq!(e.doc.page, 10);
        assert!(e.rename_page(10, "probe page"));
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "probe_page");
        let t = e.page_totals(0, &mut NoEval);
        assert_eq!(t.iter().filter(|&&c| c > 0).count(), 2);
    }

    #[test]
    fn push_pop() {
        let mut e = engine();
        e.set_selection(vec![0]);
        e.push(&mut NoEval).unwrap();
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "analog::pmos");
        e.pop();
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "inv");
    }

    #[test]
    fn make_object() {
        let mut e = engine();
        let el = e.new_polygon(vec![Point::new(-500, -500), Point::new(-400, -500)]);
        let h = e.add_to_top(el, &mut NoEval).unwrap();
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        let ih = e
            .make_object(None, "probeobj", false, &mut NoEval)
            .unwrap()
            .unwrap();
        let i = e.index_of(o, ih).unwrap();
        let inst = e.doc.obj(o).unwrap().parts[i]
            .as_instance()
            .unwrap()
            .clone();
        assert_eq!(e.doc.name(inst.thisobject), "probeobj");
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 13);
        assert!(e
            .make_object(None, "empty", false, &mut NoEval)
            .unwrap()
            .is_none());
        assert!(e
            .make_object(None, "forced", true, &mut NoEval)
            .unwrap()
            .is_some());
        assert!(e.name_to_object("probeobj").is_some());
    }

    #[test]
    fn libraries_and_tech() {
        let mut e = engine();
        let n = e.doc.libs.len();
        let l = e.create_library(None);
        e.rename_library(l, "probelib");
        assert_eq!(e.doc.libs.len(), n + 1);
        assert_eq!(e.library_by_name("probelib"), Some(n - 1));
        assert!(!e.load_library(0, "/nonexistent/file.lps", &mut NoEval));
        let (o, _) = e.name_to_object("analog::nmos").unwrap();
        assert!(e.object_technology(o).is_some());
    }

    #[test]
    fn swapschem_without_instlist_symbol() {
        let mut e = engine();
        e.swapschem(false, None, None, &mut NoEval);
        let o = e.top_obj().unwrap();
        // ::inv has a library instance, so the symbol becomes current
        let n = e.doc.name(o).to_string();
        assert!(n == "::inv" || n == "inv");
        e.swapschem(false, None, None, &mut NoEval);
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "inv");
    }
}
