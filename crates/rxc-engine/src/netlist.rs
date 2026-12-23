// SPDX-License-Identifier: MIT
// Ported from xcircuit src/tclxcircuit.c (xctcl_netlist), src/netlist.c (writenet, updatenets, MakeHierCTM)
//! The netlist commands of the engine (`netlist write`, `make`, `get`, `select`, ...).
//!
//! The netlister state persists between commands, as in XCircuit, as long as the
//! document does not change; any change makes the next netlist command start afresh
//! (the C program invalidates netlists on every edit).

use crate::{EResult, Engine, InstRef, Print};
use rxc_geom::Matrix;
use rxc_model::params::ExprEval;
use rxc_model::*;
use rxc_netlist::state::InstRef as NInst;
pub use rxc_netlist::NVal;
use rxc_netlist::{GList, Netlister};

/// What `netlist get` names.
#[derive(Clone, Debug, PartialEq)]
pub enum NetQuery {
    /// The selected element (no argument, "selected" or "here").
    Selected,
    /// A position in the reference object.
    Point(Point),
    /// A pin name of the reference instance.
    Pin(String),
}

/// Options of `netlist get`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetGetOpts {
    pub up: bool,
    pub hier: bool,
    pub canon: bool,
    pub quiet: bool,
}

/// Result of `netlist get`.
#[derive(Clone, Debug, PartialEq)]
pub enum NetGet {
    /// One name (a single net, one bus subnet or a device name); may be empty.
    Name(String),
    /// One name per subnet of a bus.
    Names(Vec<String>),
}

impl Engine {
    /// Run `f` on the netlister, which is kept between calls while the document does not
    /// change. Netlist messages become status messages.
    pub fn with_netlister<T>(
        &mut self,
        ev: &mut dyn ExprEval,
        f: impl FnOnce(&mut Netlister, &mut Doc, &mut dyn ExprEval) -> T,
    ) -> T {
        let mut n = match self.netlister.take() {
            Some((n, d)) if !crate::content_changed(&d, &self.doc) => n,
            _ => Netlister::new(),
        };
        let log0 = self.doc.log.len();
        let r = f(&mut n, &mut self.doc, ev);
        let new: Vec<String> = self
            .doc
            .log
            .get(log0..)
            .map(|s| s.to_vec())
            .unwrap_or_default();
        for m in new {
            self.prints.push(Print::Status(m));
        }
        self.netlister = Some((n, self.doc.clone()));
        r
    }

    /// The netlister's reference for an engine instance.
    pub fn net_inst(&mut self, r: InstRef) -> Option<NInst> {
        match r {
            InstRef::Page(p) => Some(NInst::Page(p)),
            InstRef::Elem { parent, handle } => self
                .index_of(parent, handle)
                .map(|i| NInst::Part(parent, i)),
            InstRef::Lib { .. } | InstRef::LibPage(_) => None,
        }
    }

    /// The engine instance of a netlister reference.
    pub fn inst_from_net(&mut self, r: NInst) -> Option<InstRef> {
        match r {
            NInst::Page(p) => Some(InstRef::Page(p)),
            NInst::Part(o, i) => self
                .handle_of(o, i)
                .map(|handle| InstRef::Elem { parent: o, handle }),
        }
    }

    /// `netlist write`: `writenet` of the current page in `mode` (spice, flatspice, sim,
    /// flatsim, pcb or a user format) with file extension `ext`. Returns (file name,
    /// bytes).
    pub fn netlist(
        &mut self,
        mode: &str,
        ext: &str,
        ev: &mut dyn ExprEval,
    ) -> EResult<(String, Vec<u8>)> {
        self.netlist_write(mode, ext, true, ev)
    }

    /// `netlist write` with the `spice_end` argument.
    pub fn netlist_write(
        &mut self,
        mode: &str,
        ext: &str,
        spice_end: bool,
        ev: &mut dyn ExprEval,
    ) -> EResult<(String, Vec<u8>)> {
        let page = self.doc.page;
        self.with_netlister(ev, |n, doc, ev| {
            n.write_mode_end(doc, ev, page, mode, ext, spice_end)
        })
    }

    /// The instance whose netlist the netlist commands need (`tinst` of
    /// `xctcl_netlist`): the instance above a symbol being edited, or the current one.
    fn netlist_tinst(&mut self) -> Option<NInst> {
        let top = self.top_obj()?;
        let st = self.doc.obj(top).map(|o| o.schemtype).unwrap_or(PRIMARY);
        let r = match self.stack.last() {
            Some(&s) if st != PRIMARY => s,
            _ => self.top,
        };
        self.net_inst(r)
    }

    /// The check `xctcl_netlist` makes before every option but "ratsnest": a valid
    /// netlist exists for the current schematic (`updatenets`).
    pub fn netlist_prepare(&mut self, quiet: bool, ev: &mut dyn ExprEval) -> EResult<()> {
        let tinst = self.netlist_tinst().ok_or("No netlist.")?;
        let r = self.with_netlister(ev, |n, doc, ev| n.update(doc, ev, tinst, quiet));
        match r {
            r if r < 0 => Err("Check circuit for infinite recursion.".into()),
            0 => Err("No netlist.".into()),
            _ => Ok(()),
        }
    }

    /// Whether the current object has netlist elements (the "ratsnest" check).
    pub fn netlist_has_elements(&mut self, ev: &mut dyn ExprEval) -> bool {
        let Some(top) = self.top_obj() else {
            return false;
        };
        self.with_netlister(ev, |n, doc, ev| n.has_elements(doc, ev, top))
    }

    /// `netlist make`: the Tcl-list netlist (`tclglobals`, `tcltoplevel`).
    pub fn netlist_make(&mut self, ev: &mut dyn ExprEval) -> EResult<NVal> {
        let top = self.top;
        let t = self.net_inst(top).ok_or("No netlist.")?;
        Ok(self.with_netlister(ev, |n, doc, ev| n.make(doc, ev, t)))
    }

    /// The push stack as the C list (most recent first) in netlister references.
    fn net_stack(&mut self) -> Vec<NInst> {
        let st: Vec<InstRef> = self.stack.iter().rev().copied().collect();
        st.into_iter().filter_map(|r| self.net_inst(r)).collect()
    }

    /// `GetHierarchy(&areawin->stack, canonical)` (with `extra` pushed on the stack).
    fn hierarchy(
        &mut self,
        extra: Option<NInst>,
        canonical: bool,
        ev: &mut dyn ExprEval,
    ) -> Option<String> {
        let mut st = self.net_stack();
        if let Some(x) = extra {
            st.insert(0, x);
        }
        let top = self.top;
        let t = self.net_inst(top)?;
        self.with_netlister(ev, |n, doc, ev| n.hierarchy(doc, ev, &st, t, canonical))
    }

    /// Placement of an instance.
    fn placement(&mut self, r: InstRef) -> Option<(Point, f32, f32)> {
        self.instance(r).map(|i| (i.position, i.scale, i.rotation))
    }

    /// `MakeHierCTM`: the transformation of the hierarchical selection.
    pub fn hier_ctm(&mut self) -> Matrix {
        let mut m = Matrix::identity();
        let hs = self.hierstack.clone();
        for r in hs.iter().rev() {
            if let Some((p, s, rot)) = self.placement(*r) {
                m.mult(p, s, rot);
            }
        }
        m
    }

    /// `netlist get`. Errors with an empty message are the C `Fprintf(stderr, ...)`
    /// followed by `TCL_ERROR` (the message is printed).
    pub fn netlist_get(
        &mut self,
        q: NetQuery,
        o: NetGetOpts,
        ev: &mut dyn ExprEval,
    ) -> EResult<NetGet> {
        let fail = |e: &mut Engine, m: &str| -> EResult<NetGet> {
            e.fprintf(m);
            Err(String::new())
        };
        let empty = || Ok(NetGet::Name(String::new()));
        let mut refinstance = self.hierstack.last().copied().unwrap_or(self.top);
        let mut locctm: Option<Matrix> = None;
        let refobject;
        if o.up {
            let next = if self.hierstack.is_empty() {
                match self.stack.last() {
                    None => {
                        if o.quiet {
                            return empty();
                        }
                        return fail(
                            self,
                            "Option \"up\" used, but current page is the top of the schematic\n",
                        );
                    }
                    Some(&s) => s,
                }
            } else {
                let n = self.hierstack.len();
                match n.checked_sub(2).and_then(|k| self.hierstack.get(k)) {
                    None => {
                        if o.quiet {
                            return empty();
                        }
                        return fail(
                            self,
                            "Option \"up\" used, but current page is the top of the drawing stack\n",
                        );
                    }
                    Some(&s) => s,
                }
            };
            let mut m = Matrix::identity();
            if let Some((p, s, r)) = self.placement(refinstance) {
                m.pre_mult(p, s, r);
            }
            locctm = Some(m);
            refinstance = next;
            refobject = self.inst_obj(next).ok_or("No netlist.")?;
        } else {
            refobject = self.top_obj().ok_or("No netlist.")?;
        }

        let mut refpt = match q {
            NetQuery::Selected => {
                if self.sel.is_empty() {
                    if o.hier {
                        let h = self.hierarchy(None, o.canon, ev).unwrap_or_default();
                        return Ok(NetGet::Name(h));
                    }
                    return fail(self, "Either select an element or use \"-hier\"\n");
                }
                if self.sel.len() != 1 {
                    return fail(self, "Choose only one network element\n");
                }
                let i = self.sel.first().copied().unwrap_or(0);
                let Some(el) = self.top_part(i).cloned() else {
                    return fail(self, "Error:  No network found!\n");
                };
                match &el.kind {
                    Kind::Label(l) => {
                        if l.pin != LOCAL && l.pin != GLOBAL {
                            return fail(self, "Selected label is not a pin\n");
                        }
                        l.position
                    }
                    Kind::Polygon(p) => {
                        if rxc_netlist::connect::nonnetwork(p.style) {
                            return fail(self, "Selected polygon is not a wire\n");
                        }
                        p.points.first().copied().unwrap_or_default()
                    }
                    Kind::Instance(_) => {
                        let top = self.top_obj().ok_or("No netlist.")?;
                        let sobj = self.sel_obj().ok_or("No netlist.")?;
                        let Some(h) = self.handle_of(sobj, i) else {
                            return fail(self, "Error:  No network found!\n");
                        };
                        let ninst = InstRef::Elem {
                            parent: sobj,
                            handle: h,
                        };
                        let Some(nn) = self.net_inst(ninst) else {
                            return fail(self, "Error:  No network found!\n");
                        };
                        let is_call =
                            self.with_netlister(ev, |n, doc, ev| n.is_call(doc, ev, top, nn));
                        if !is_call {
                            return fail(self, "Selected instance is not a circuit component\n");
                        }
                        let Some(prefix) = self.hierarchy(Some(nn), o.canon, ev) else {
                            return empty();
                        };
                        let dev = if o.hier {
                            prefix
                        } else {
                            match prefix.rfind('/') {
                                Some(k) => prefix.get(k + 1..).unwrap_or("").to_string(),
                                None => prefix,
                            }
                        };
                        return Ok(NetGet::Name(dev));
                    }
                    _ => return fail(self, "Error:  No network found!\n"),
                }
            }
            NetQuery::Point(p) => p,
            NetQuery::Pin(name) => {
                let instofname = self.hierstack.last().copied().unwrap_or(self.top);
                let ni = self.net_inst(instofname);
                let loc = match ni {
                    Some(ni) => {
                        self.with_netlister(ev, |n, doc, ev| n.pin_location(doc, ev, ni, &name))
                    }
                    None => None,
                };
                match loc {
                    Some(p) => p,
                    None => {
                        if o.quiet {
                            return empty();
                        }
                        let mut m = String::from("Cannot find position for pin ");
                        m.push_str(&rxc_tcl_element(&name));
                        return Err(m);
                    }
                }
            }
        };
        if let Some(m) = locctm {
            refpt = m.transform(refpt);
        }
        let rinst = self.net_inst(refinstance);
        let net = self.with_netlister(ev, |n, doc, ev| n.net_at(doc, ev, refobject, rinst, refpt));
        let Some(net) = net else {
            if o.quiet {
                return empty();
            }
            return fail(self, "Error:  No network found!\n");
        };
        let master = match self.doc.obj(refobject) {
            Some(ob) if ob.schemtype == SECONDARY => ob.symschem.unwrap_or(refobject),
            _ => refobject,
        };
        let mut prefix = String::new();
        if o.hier {
            if let Some(p) = self.hierarchy(None, o.canon, ev) {
                prefix = p;
                if !prefix.ends_with('/') {
                    prefix.push('/');
                }
            }
        }
        let names = self.with_netlister(ev, |n, doc, ev| {
            n.net_names(doc, ev, &net, master, &prefix, rinst)
        });
        if net.list.len() <= 1 {
            Ok(NetGet::Name(names.into_iter().next().unwrap_or_default()))
        } else {
            Ok(NetGet::Names(names))
        }
    }

    /// The net named `name` in the current object (`nametonet`).
    fn net_by_name(&mut self, name: &str, ev: &mut dyn ExprEval) -> Option<(ObjId, GList)> {
        let top = self.top_obj()?;
        let t = self.top;
        let ti = self.net_inst(t);
        let g = self.with_netlister(ev, |n, doc, ev| n.net_named(doc, ev, top, ti, name))?;
        Some((top, g))
    }

    /// `netlist highlight <name>`: highlight the named net ([`Engine::highlights`]) and
    /// return its net number(s). None: no such network.
    pub fn netlist_highlight(&mut self, name: &str, ev: &mut dyn ExprEval) -> Option<Vec<i32>> {
        let (_, g) = self.net_by_name(name, ev)?;
        self.highlight_named(&g, ev);
        Some(if g.list.is_empty() {
            vec![g.id]
        } else {
            g.list.iter().map(|b| b.netid).collect()
        })
    }

    /// `netlist position <name>`: a position on the named net. Outer None: no such
    /// network; inner None: the net has no position.
    pub fn netlist_position(&mut self, name: &str, ev: &mut dyn ExprEval) -> Option<Option<Point>> {
        let (top, g) = self.net_by_name(name, ev)?;
        Some(self.with_netlister(ev, |n, doc, ev| n.net_position(doc, ev, &g, top)))
    }

    /// `netlist select <name>`: select the labels and wires of the named net; returns
    /// their handles. None: no such network.
    pub fn netlist_select(
        &mut self,
        name: &str,
        ev: &mut dyn ExprEval,
    ) -> Option<Vec<crate::Handle>> {
        let (top, g) = self.net_by_name(name, ev)?;
        self.unselect_all();
        let els = self.with_netlister(ev, |n, doc, ev| n.net_elements(doc, ev, top, &g));
        let mut hs = Vec::new();
        for i in els.labels.into_iter().chain(els.polygons) {
            if let Some(h) = self.handle_of(top, i) {
                self.sel.push(i);
                hs.push(h);
            }
        }
        Some(hs)
    }

    /// `netlist parse <mode>`
    pub fn netlist_parse(&mut self, mode: &str, ev: &mut dyn ExprEval) -> String {
        let Some(mut master) = self.top_obj() else {
            return String::new();
        };
        if let Some(ob) = self.doc.obj(master) {
            if ob.schemtype == SECONDARY {
                if let Some(s) = ob.symschem {
                    master = s;
                }
            }
        }
        let st = self.doc.obj(master).map(|o| o.schemtype).unwrap_or(PRIMARY);
        let cfrom = match self.stack.last() {
            Some(&s) if st != PRIMARY => self.inst_obj(s),
            _ => None,
        };
        let t = self.top;
        let Some(ti) = self.net_inst(t) else {
            return String::new();
        };
        self.with_netlister(ev, |n, doc, ev| n.parse(doc, ev, cfrom, master, ti, mode))
            .unwrap_or_default()
    }

    /// `netlist autonumber [-forget]`
    pub fn netlist_autonumber(&mut self, forget: bool, ev: &mut dyn ExprEval) {
        let Some(top) = self.top_obj() else { return };
        let t = self.top;
        let Some(ti) = self.net_inst(t) else { return };
        self.with_netlister(ev, |n, doc, ev| n.autonumber(doc, ev, top, ti, forget));
    }

    /// `netlist ratsnest`: replace the wires of the current schematic by a rat's nest.
    pub fn netlist_ratsnest(&mut self, ev: &mut dyn ExprEval) {
        let t = self.top;
        let Some(ti) = self.net_inst(t) else { return };
        let (style, width) = (self.settings.style, self.settings.linewidth);
        self.with_netlister(ev, |n, doc, ev| n.ratsnest(doc, ev, ti, style, width));
        self.sel.clear();
        self.hierstack.clear();
        self.calcbbox_top(ev);
    }

    /// `netlist update`: destroy and regenerate the current netlist.
    pub fn netlist_update(&mut self, quiet: bool, ev: &mut dyn ExprEval) -> EResult<()> {
        let top = self.top_obj().ok_or("Failure to generate a network.")?;
        let t = self.top;
        let ti = self.net_inst(t).ok_or("Failure to generate a network.")?;
        let r = self.with_netlister(ev, |n, doc, ev| {
            n.destroy(doc, ev, top);
            n.update(doc, ev, ti, quiet)
        });
        match r {
            r if r < 0 => Err("Check circuit for infinite recursion.".into()),
            0 => Err("Failure to generate a network.".into()),
            _ => Ok(()),
        }
    }

    /// A page object given by number (1-based for the master, 0-based for the secondary
    /// in the C code) or name (`NameToPageObject`).
    fn page_object_arg(&self, a: &str, one_based: bool) -> Result<(Option<ObjId>, usize), ()> {
        match a.trim().parse::<i64>() {
            Ok(v) => {
                let v = if one_based { v - 1 } else { v };
                let p = usize::try_from(v).map_err(|_| ())?;
                Ok((self.doc.pages.get(p).and_then(|pg| pg.object()), p))
            }
            Err(_) => match self.page_by_name(a) {
                Some(p) => Ok((self.doc.pages.get(p).and_then(|pg| pg.object()), p)),
                None => Ok((None, usize::MAX)),
            },
        }
    }

    /// `netlist unconnect [<secondary>]`
    pub fn netlist_unconnect(
        &mut self,
        secondary: Option<&str>,
        ev: &mut dyn ExprEval,
    ) -> EResult<()> {
        let slave = match secondary {
            Some(a) => {
                let numeric = a.trim().parse::<i64>().is_ok();
                let (o, p) = self
                    .page_object_arg(a, false)
                    .map_err(|_| "Bad page number for secondary schematic")?;
                if numeric && p >= self.doc.pages.len() {
                    return Err("Bad page number for secondary schematic".into());
                }
                match o {
                    Some(o) if self.doc.is_page(o).is_some() => o,
                    _ => return Err("Error determining secondary schematic".into()),
                }
            }
            None => self
                .top_obj()
                .ok_or("Error determining secondary schematic")?,
        };
        let ss = self.doc.obj(slave).and_then(|o| o.symschem);
        let Some(master) = ss.filter(|&m| self.doc.obj(m).is_some_and(|o| o.schemtype == PRIMARY))
        else {
            return Err("Page is not a secondary schematic".into());
        };
        self.with_netlister(ev, |n, doc, ev| n.destroy(doc, ev, master));
        if let Some(o) = self.doc.obj_mut(slave) {
            o.schemtype = PRIMARY;
            o.symschem = None;
        }
        Ok(())
    }

    /// `netlist connect <primary> [<secondary>]`
    pub fn netlist_connect(
        &mut self,
        primary: &str,
        secondary: Option<&str>,
        ev: &mut dyn ExprEval,
    ) -> EResult<()> {
        let slave = match secondary {
            Some(a) => {
                let numeric = a.trim().parse::<i64>().is_ok();
                let (o, p) = self
                    .page_object_arg(a, false)
                    .map_err(|_| "Bad page number for secondary schematic")?;
                if numeric && p >= self.doc.pages.len() {
                    return Err("Bad page number for secondary schematic".into());
                }
                match o {
                    Some(o) if self.doc.is_page(o).is_some() => o,
                    _ => return Err("Error determining secondary schematic".into()),
                }
            }
            None => {
                let s = self
                    .top_obj()
                    .ok_or("Error determining secondary schematic")?;
                self.with_netlister(ev, |n, doc, ev| n.destroy(doc, ev, s));
                s
            }
        };
        let (_, mpage) = self
            .page_object_arg(primary, true)
            .map_err(|_| "Bad page number for master schematic")?;
        let master = match self.doc.pages.get(mpage).and_then(|p| p.object()) {
            Some(m) => m,
            None => return Err("Bad page number for master schematic".into()),
        };
        if mpage == self.doc.page {
            return Err("Attempt to specify schematic as its own master".into());
        }
        if self.doc.obj(master).and_then(|o| o.symschem) == Some(slave) {
            return Err(
                "Attempt to create recursive primary/secondary schematic relationship".into(),
            );
        }
        self.with_netlister(ev, |n, doc, ev| n.destroy(doc, ev, master));
        if let Some(o) = self.doc.obj_mut(slave) {
            o.schemtype = SECONDARY;
            o.symschem = Some(master);
        }
        Ok(())
    }

    /// `netlist goto [<hierarchical name>]`: make the named device of the schematic
    /// hierarchy the current object. Err: not a valid network.
    pub fn netlist_goto(&mut self, name: Option<&str>, ev: &mut dyn ExprEval) -> EResult<()> {
        let schemtop = self.stack.first().copied().unwrap_or(self.top);
        let mut path = vec![schemtop];
        if let Some(name) = name {
            let ct = self.net_inst(schemtop).ok_or("Not a valid network.")?;
            let lookup = |doc: &Doc, nm: &str| -> Option<ObjId> { name_to_object_doc(doc, nm) };
            let insts = self
                .with_netlister(ev, |n, doc, ev| {
                    n.hier_name_to_insts(doc, ev, ct, name, &lookup)
                })
                .ok_or("Not a valid network.")?;
            for i in insts {
                let r = self.inst_from_net(i).ok_or("Not a valid network.")?;
                path.push(r);
            }
        }
        let Some(newtop) = path.pop() else {
            return Err("Not a valid network.".into());
        };
        self.stack = path;
        self.top = newtop;
        self.setpage();
        self.refresh();
        if let Some(o) = self.top_obj() {
            let (st, ss) = self
                .doc
                .obj(o)
                .map(|x| (x.schemtype, x.symschem))
                .unwrap_or((PRIMARY, None));
            if st != PRIMARY && ss.is_some() {
                self.swapschem(false, None, None, ev);
            }
        }
        Ok(())
    }
}

/// `NameToObject(name, NULL, TRUE)` on a document.
fn name_to_object_doc(doc: &Doc, name: &str) -> Option<ObjId> {
    let notech = !name.contains("::");
    let mut ret = None;
    let mut preferred = false;
    for l in &doc.libs {
        for (inst, _) in &l.instlist {
            let full = doc.name(inst.thisobject);
            let cmp = if notech {
                crate::edit::canonical_name(full)
            } else {
                full
            };
            if cmp == name && (ret.is_none() || !preferred) {
                ret = Some(inst.thisobject);
                preferred = doc
                    .obj(inst.thisobject)
                    .and_then(|o| o.technology())
                    .and_then(|t| doc.technology(t))
                    .is_some_and(|t| t.flags & TECH_PREFER != 0);
            }
        }
    }
    if ret.is_some() {
        return ret;
    }
    (0..doc.pages.len())
        .filter_map(|p| doc.pages.get(p).and_then(|pg| pg.object()))
        .find(|&o| doc.name(o) == name)
}

/// `Tcl_AppendElement` text of one word (braced if needed), without the separator.
fn rxc_tcl_element(s: &str) -> String {
    let needs = s.is_empty()
        || s.chars().any(|c| {
            c.is_whitespace() || matches!(c, '{' | '}' | '[' | ']' | '$' | '"' | ';' | '\\')
        });
    if needs {
        format!("{{{s}}}")
    } else {
        s.to_string()
    }
}
