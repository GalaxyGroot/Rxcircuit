// SPDX-License-Identifier: MIT
// Ported from xcircuit src/files.c (importfile, loadfile mode 1, importfromlibrary), src/render.c (loadbackground, parse_bg)
//! `page import xcircuit|background` and `library import`.

use crate::{EResult, Engine, InstRef};
use rxc_model::params::ExprEval;
use rxc_model::*;

/// Largest background file scanned for its bounding box (bytes).
const MAX_BG_FILE: u64 = 64 << 20;

impl Engine {
    /// `importfile`: load each file into the current page without clearing it
    /// (`loadfile(1, -1)`): the elements and parameters of the file's (first) page are
    /// added to the current page, its objects to the libraries; further pages of a
    /// multi-page file become new pages.
    pub fn import_files(&mut self, files: &[String], ev: &mut dyn ExprEval) {
        if self.eventmode == crate::CATALOG_MODE {
            self.wprintf("Cannot import a file while in the library window.");
            return;
        }
        for f in files {
            self.import_file(f, ev);
        }
        self.calcbbox_top(ev);
    }

    fn import_file(&mut self, name: &str, ev: &mut dyn ExprEval) {
        let cur = self.doc.page;
        let Some(curobj) = self.doc.top() else {
            return;
        };
        let npages = self.doc.pages.len();
        let tpage = (0..npages)
            .find(|&p| self.doc.pages.get(p).is_some_and(|x| x.pageinst.is_none()))
            .unwrap_or(npages);
        if tpage >= 255 {
            self.wprintf("Out of available pages!");
            return;
        }
        self.doc.page = tpage;
        let r = rxc_format::loadfile(&mut self.doc, &self.env, ev, name);
        self.doc.page = cur;
        let tobj = self.doc.pages.get(tpage).and_then(|p| p.object());
        if let Err(m) = r {
            self.wprintf(m);
        }
        let Some(tobj) = tobj else {
            self.drop_page_slot(tpage, npages);
            return;
        };
        // Merge the loaded page into the current one.
        let (parts, params) = match self.doc.obj_mut(tobj) {
            Some(o) => (std::mem::take(&mut o.parts), std::mem::take(&mut o.params)),
            None => (Vec::new(), Vec::new()),
        };
        if let Some(o) = self.doc.obj_mut(curobj) {
            for p in params {
                if o.params.iter().all(|x| x.key != p.key) {
                    o.params.push(p);
                }
            }
        }
        for e in parts {
            self.push_part(curobj, e);
        }
        // The page header settings of the file apply to the current page.
        if let Some(src) = self.doc.pages.get(tpage).cloned() {
            if let Some(p) = self.doc.pages.get_mut(cur) {
                p.wirewidth = src.wirewidth;
                p.outscale = src.outscale;
                p.orient = src.orient;
                p.gridspace = src.gridspace;
                p.snapspace = src.snapspace;
                p.drawingscale = src.drawingscale;
                p.coordstyle = src.coordstyle;
            }
        }
        self.drop_page_slot(tpage, npages);
        self.incr_changes(curobj);
    }

    /// Free page slot `p` used to load a file; drop it if it was added at the end.
    fn drop_page_slot(&mut self, p: usize, npages: usize) {
        if let Some(pg) = self.doc.pages.get_mut(p) {
            *pg = Page::new();
        }
        while self.doc.pages.len() > npages
            && self.doc.pages.last().is_some_and(|x| x.pageinst.is_none())
        {
            self.doc.pages.pop();
        }
    }

    /// `page import background|postscript <file>` (`loadbackground`): use a PostScript
    /// file as the page background (recorded with its bounding box; Rxcircuit does not
    /// render it).
    pub fn import_background(&mut self, name: &str) {
        let page = self.doc.page;
        let psscale = rxc_format::reader::getpsscale(
            &self.doc,
            self.doc.pages.get(page).map(|p| p.outscale).unwrap_or(1.0),
            page,
        );
        let mut bbox = None;
        match read_limited(name, MAX_BG_FILE) {
            None => self.fprintf("Failure to open background file to get bounding box info\n"),
            Some(d) => {
                let mut found = false;
                for line in d.split(|&c| c == b'\n') {
                    let line = line.get(..255.min(line.len())).unwrap_or(line);
                    if find(line, b"end_insert").is_some() {
                        found = true;
                        break;
                    }
                    if let Some(k) = find(line, b"BoundingBox:") {
                        if find(line, b"(atend)").is_none() {
                            let v = scan_ints(line.get(k + 12..).unwrap_or(&[]), 4);
                            let g = |i: usize| v.get(i).copied().unwrap_or(0);
                            let conv = |x: i64| -> i64 {
                                if psscale.is_finite() && psscale != 0.0 {
                                    ((x as f32) / psscale) as i64
                                } else {
                                    0
                                }
                            };
                            let (llx, lly, urx, ury) =
                                (conv(g(0)), conv(g(1)), conv(g(2)), conv(g(3)));
                            let s16 = |x: i64| x.clamp(i16::MIN.into(), i16::MAX.into()) as i16;
                            bbox = Some(BBox {
                                lowerleft: Point::new(s16(llx), s16(lly)),
                                width: (urx - llx) as u16,
                                height: (ury - lly) as u16,
                            });
                            found = true;
                            break;
                        }
                    }
                }
                if !found {
                    self.wprintf("Error: end of file before end of insert.");
                }
            }
        }
        if let Some(p) = self.doc.pages.get_mut(page) {
            p.background.name = Some(name.to_string());
            if let Some(b) = bbox {
                p.background.bbox = b;
            }
        }
    }

    /// `library [lib] import <file> <object>` (`importfromlibrary`): load one object
    /// (and the objects it depends on) from a library file into library `lib` (a new
    /// library if `lib` is None).
    pub fn import_from_library(
        &mut self,
        lib: Option<usize>,
        libname: &str,
        objname: &str,
        ev: &mut dyn ExprEval,
    ) -> EResult<()> {
        let path = self.env.find(libname, ".lps");
        let Some(path) = path else {
            self.fprintf(format!("Cannot open library {libname} for import.\n"));
            return Ok(());
        };
        let inname = path.to_string_lossy().to_string();
        let Some(data) = read_limited(&inname, 256 << 20) else {
            self.fprintf(format!("Cannot open library {libname} for import.\n"));
            return Ok(());
        };
        // The header up to the object's definition: version and dependency list.
        let mut version = String::from("2.0");
        let mut dependencies = false;
        let mut found = false;
        for line in data.split(|&c| c == b'\n') {
            let line = line.get(..148.min(line.len())).unwrap_or(line);
            if line.first() == Some(&b'/') {
                let s = if line.get(1) == Some(&b'@') { 2 } else { 1 };
                let kw: Vec<u8> = line
                    .get(s..)
                    .unwrap_or(&[])
                    .iter()
                    .copied()
                    .skip_while(|c| c.is_ascii_whitespace())
                    .take_while(|c| !c.is_ascii_whitespace())
                    .collect();
                if kw == objname.as_bytes() {
                    found = true;
                    break;
                }
            } else if line.first() == Some(&b'%') {
                let t: Vec<u8> = line
                    .get(1..)
                    .unwrap_or(&[])
                    .iter()
                    .copied()
                    .skip_while(|c| c.is_ascii_whitespace())
                    .collect();
                if let Some(v) = t.strip_prefix(b"Version:") {
                    let w: String = String::from_utf8_lossy(v.get(1..).unwrap_or(&[]))
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(20)
                        .collect();
                    version = w;
                } else if t.starts_with(b"Depend") {
                    dependencies = true;
                }
            }
        }
        if !found {
            self.wprintf("Error in library.");
            return Ok(());
        }
        if rxc_model::compare_version(&version, "3.2") < 0 && !dependencies {
            self.fprintf(
                "Library does not have dependency list and cannot be trusted.\nLoad and rewrite library to update.\n",
            );
            return Ok(());
        }
        let target = match lib {
            Some(l) if l < self.doc.libs.len() => l,
            _ => self.create_library(None),
        };
        // Load the whole file into a scratch library, keep the object and what it
        // uses, and drop the rest.
        let scratch = self.create_library(Some("(import)"));
        let target = if target >= scratch {
            target + 1
        } else {
            target
        };
        let mode = rxc_format::reader::LIBRARY + scratch as i32;
        let loaded = rxc_format::loadlibrary(&mut self.doc, &self.env, ev, &inname, mode);
        let lib_objs: Vec<ObjId> = self
            .doc
            .libs
            .get(scratch)
            .map(|l| l.objects.clone())
            .unwrap_or_default();
        let canon = |doc: &Doc, o: ObjId| -> bool {
            let n = doc.name(o);
            n == objname || crate::edit::canonical_name(n) == objname
        };
        let mut keep: Vec<ObjId> = Vec::new();
        if loaded {
            if let Some(&root) = lib_objs.iter().find(|&&o| canon(&self.doc, o)) {
                let mut todo = vec![root];
                while let Some(o) = todo.pop() {
                    if keep.contains(&o) || !lib_objs.contains(&o) {
                        continue;
                    }
                    keep.push(o);
                    if let Some(ob) = self.doc.obj(o) {
                        for e in &ob.parts {
                            if let Some(i) = e.as_instance() {
                                todo.push(i.thisobject);
                            }
                        }
                        if let Some(s) = ob.symschem {
                            todo.push(s);
                        }
                    }
                }
            }
        }
        let removed = if scratch < self.doc.libs.len() {
            Some(self.doc.libs.remove(scratch))
        } else {
            None
        };
        let target = if target > scratch { target - 1 } else { target };
        if let Some(sl) = removed {
            // keep the definition order of the file
            let order: Vec<ObjId> = sl
                .objects
                .iter()
                .copied()
                .filter(|o| keep.contains(o))
                .collect();
            if let Some(t) = self.doc.libs.get_mut(target) {
                for o in &order {
                    t.objects.push(*o);
                }
                for (i, v) in sl.instlist.iter().cloned() {
                    if keep.contains(&i.thisobject) {
                        t.instlist.push((i, v));
                    }
                }
            }
        }
        // the technology of the file counts as imported (not completely loaded)
        for t in &mut self.doc.technologies {
            if t.filename.as_deref() == Some(inname.as_str()) {
                t.flags |= TECH_IMPORTED;
            }
        }
        if matches!(self.top, InstRef::LibPage(l) if l == target) {
            self.compose_library(target, ev);
        }
        Ok(())
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `sscanf("%d %d ...")`: up to `n` integers.
fn scan_ints(s: &[u8], n: usize) -> Vec<i64> {
    let text = String::from_utf8_lossy(s);
    let mut v = Vec::new();
    for w in text.split_whitespace().take(n) {
        let b = w.as_bytes();
        let k = usize::from(matches!(b.first(), Some(b'-') | Some(b'+')));
        let d = b
            .get(k..)
            .map(|x| x.iter().take_while(|c| c.is_ascii_digit()).count())
            .unwrap_or(0);
        match w.get(..k + d).and_then(|x| x.parse::<i64>().ok()) {
            Some(x) if d > 0 => v.push(x),
            _ => break,
        }
    }
    v
}

#[cfg(not(target_arch = "wasm32"))]
fn read_limited(name: &str, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(name).ok()?;
    let mut v = Vec::new();
    f.take(max).read_to_end(&mut v).ok()?;
    Some(v)
}

#[cfg(target_arch = "wasm32")]
fn read_limited(_name: &str, _max: u64) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints() {
        assert_eq!(scan_ints(b" 1 -2 30 4 5", 4), vec![1, -2, 30, 4]);
        assert_eq!(scan_ints(b"1 x 3", 4), vec![1]);
        assert_eq!(find(b"abc", b"bc"), Some(1));
        assert_eq!(find(b"a", b"bc"), None);
    }
}
