// SPDX-License-Identifier: MIT
// Ported from xcircuit src/netlist.c (gennetlist, gencalls, search_on_siblings, searchconnect, make_tmp_pin, new_tmp_pin, new_global_pin, addpoly, promote_net, mergenetlist, netmerge, mergenets, removecall, addpin, addglobalpin, addcall, addport, addportcall, pointtonet, pintonet, nametonet, createnets, destroynets, freetemplabels, freenets, freeglobals, cleartraversed, checkvalid, updatenets), src/schema.c (setobjecttype)
//! Connectivity: nets of wires and pins, ports, calls into subcircuits, global nets.

use crate::state::*;
use crate::strings::*;
use rxc_geom::{inv_transform_points, transform_points, Matrix};
use rxc_model::*;

/// Recursion bound for hierarchy walks (the C code relies on `cleartraversed` failing at
/// `HIERARCHY_LIMIT` before the others recurse).
pub const DEPTH_LIMIT: usize = HIERARCHY_LIMIT + 8;

impl Cx<'_> {
    /// `setobjecttype`
    pub fn setobjecttype(&mut self, o: ObjId) -> bool {
        let st = self.schemtype(o);
        if st == NONETWORK {
            return false;
        }
        if st != PRIMARY && st != SECONDARY {
            let has_info = self.doc.obj(o).is_some_and(|x| {
                x.parts
                    .iter()
                    .any(|e| e.as_label().is_some_and(|l| l.pin == INFO))
            });
            let sym = self.symschem(o);
            if let Some(x) = self.doc.obj_mut(o) {
                if x.schemtype == FUNDAMENTAL {
                    x.schemtype = SYMBOL;
                }
                if sym.is_none() && has_info {
                    x.schemtype = FUNDAMENTAL;
                }
            }
        }
        let st = self.schemtype(o);
        if self.symschem(o).is_some() && st == SYMBOL {
            false
        } else {
            !(st == TRIVIAL || st == FUNDAMENTAL)
        }
    }

    fn instance_obj_at(&self, o: ObjId, i: usize) -> Option<ObjId> {
        self.part(o, i)
            .and_then(|e| e.as_instance())
            .map(|x| x.thisobject)
    }

    /// Does `inst` have an instance value for parameter `key` (`match_instance_param`)?
    fn has_inst_param(&self, inst: InstRef, key: &str) -> bool {
        self.inst(inst)
            .is_some_and(|i| i.params.iter().any(|p| p.key == key))
    }

    // ----- gennetlist ----------------------------------------------------------------

    /// `gennetlist`
    pub fn gennetlist(&mut self, thisinst: InstRef, depth: usize) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let Some(thisobject) = self.inst_obj(thisinst) else {
            return;
        };
        self.setobjecttype(thisobject);
        if self.schemtype(thisobject) == NONETWORK {
            return;
        }
        let visited =
            self.labels_head(thisobject).is_some() || self.polys_head(thisobject).is_some();

        if !visited && self.schemtype(thisobject) == SYMBOL {
            if let Some(ss) = self.symschem(thisobject) {
                if self.polys_head(ss).is_none() && self.labels_head(ss).is_none() {
                    match self.doc.is_page(ss) {
                        None => {
                            self.msg("Error: associated schematic is not a page!");
                            return;
                        }
                        Some(n) => self.gennetlist(InstRef::Page(n), depth + 1),
                    }
                }
                let has_pin = self.doc.obj(thisobject).is_some_and(|x| {
                    x.parts
                        .iter()
                        .any(|e| e.as_label().is_some_and(|l| l.pin != 0 && l.pin != INFO))
                });
                if !has_pin && !self.doc.obj(ss).is_some_and(|x| x.infolabels) {
                    let n = self.name(thisobject);
                    self.msg(format!("Warning:  Symbol {n} has no pins!"));
                }
            }
        }

        let pschem = self.pschem(thisobject);
        let mut nextnet = self.netmax(pschem) + 1;
        let newlist = self.newg(GList::net(-1));
        let mut netlist: Option<G> = None;
        let npages = self.doc.pages.len();

        let mut j = 0;
        while j < npages {
            let (cinst, cschem);
            if self.schemtype(pschem) != PRIMARY {
                j = npages;
                cinst = thisinst;
                cschem = thisobject;
            } else {
                let Some(pi) = self.page_inst(j) else {
                    j += 1;
                    continue;
                };
                let Some(po) = self.inst_obj(pi) else {
                    j += 1;
                    continue;
                };
                if po != pschem
                    && (self.schemtype(po) != SECONDARY || self.symschem(po) != Some(pschem))
                {
                    j += 1;
                    continue;
                }
                cinst = pi;
                cschem = po;
                j += 1;
            }

            let old_parts = self.nparts(cschem);
            let cst = self.schemtype(cschem);
            let recurse_type = cst == PRIMARY
                || cst == SECONDARY
                || (cst == SYMBOL && self.symschem(cschem).is_none());

            // Part 1: recursion
            if !visited && recurse_type {
                for i in 0..old_parts {
                    let Some(gobj) = self.instance_obj_at(cschem, i) else {
                        continue;
                    };
                    let geninst = InstRef::Part(cschem, i);
                    let (callobj, callinst) = match self.symschem(gobj) {
                        Some(s) => match self.doc.is_page(s) {
                            None => {
                                self.msg("Error: associated schematic is not a page!");
                                continue;
                            }
                            Some(n) => (s, InstRef::Page(n)),
                        },
                        None => (gobj, geninst),
                    };
                    if callobj == pschem {
                        continue;
                    }
                    self.gennetlist(callinst, depth + 1);
                    if self.symschem(gobj).is_some() {
                        self.gennetlist(geninst, depth + 1);
                    }
                }
            }

            // Part 2: pin labels
            for i in 0..old_parts {
                let Some((pin, raw)) = self
                    .part(cschem, i)
                    .and_then(|e| e.as_label())
                    .map(|l| (l.pin, l.string.clone()))
                else {
                    continue;
                };
                let clab = LabRef::Obj(cschem, i);
                if pin != 0 && pin != INFO {
                    let mut labinst = None;
                    for p in &raw {
                        if let StringPart::ParamStart(key) = p {
                            if self.has_inst_param(cinst, key) {
                                labinst = Some(cinst);
                                break;
                            }
                        }
                    }
                    if visited && labinst.is_none() {
                        let found = self.label_list(pschem).into_iter().any(|l| {
                            self.lent(l)
                                .is_some_and(|e| e.label == clab && e.cinst.is_none())
                        });
                        if found {
                            continue;
                        }
                    } else if visited {
                        netlist = None;
                    } else {
                        let pos = self.label_pos(clab);
                        netlist = self.pointtonet(cschem, Some(cinst), pos);
                    }

                    let mut tmplist: Option<G>;
                    if let (Some(ss), true) =
                        (self.symschem(pschem), self.schemtype(pschem) == SYMBOL)
                    {
                        tmplist = self.pintonet(ss, Some(cinst), clab);
                        if tmplist.is_none() {
                            let r = self.resolve(&raw, None);
                            let snew =
                                String::from_utf8_lossy(&rxc_model::params::textprint_resolved(&r))
                                    .into_owned();
                            let (pn, sn) = (self.name(pschem), self.name(ss));
                            self.msg(format!(
                                "Warning:  Pin \"{snew}\" in symbol {pn} has no connection in schematic {sn}"
                            ));
                            self.set_id(newlist, nextnet);
                            nextnet += 1;
                            tmplist = Some(newlist);
                        }
                    } else {
                        tmplist = self.pintonet(pschem, Some(cinst), clab);
                        if let Some(t) = tmplist {
                            if let Some(g) = self.gm(t) {
                                for b in g.list.iter_mut() {
                                    if b.netid == 0 {
                                        b.netid = nextnet;
                                        nextnet += 1;
                                    }
                                }
                            }
                        }
                    }

                    if pin == LOCAL {
                        if let Some(t) = tmplist {
                            self.addpin(cschem, labinst, clab, t);
                            if let Some(nl) = netlist {
                                self.mergenets(pschem, nl, t);
                            }
                        } else if netlist.is_none() {
                            self.set_id(newlist, nextnet);
                            nextnet += 1;
                            match self.break_up_bus(clab, Some(cinst), newlist) {
                                Some(bp) => {
                                    let last = self.g(bp).list.last().map(|b| b.netid).unwrap_or(0);
                                    nextnet = last + 1;
                                    netlist = self.addpin(cschem, labinst, clab, bp);
                                }
                                None => {
                                    netlist = self.addpin(cschem, labinst, clab, newlist);
                                }
                            }
                        } else if let Some(nl) = netlist {
                            netlist = self.addpin(cschem, labinst, clab, nl);
                        }
                    } else if pin == GLOBAL {
                        let t = match tmplist {
                            Some(t) => t,
                            None => {
                                let gm = self.globalmax() - 1;
                                self.set_id(newlist, gm);
                                newlist
                            }
                        };
                        self.addglobalpin(cschem, Some(cinst), clab, t);
                        self.addpin(cschem, labinst, clab, t);
                        if let Some(nl) = netlist {
                            self.mergenets(pschem, nl, t);
                        }
                    }
                } else if pin == INFO {
                    if let Some(x) = self.doc.obj_mut(cschem) {
                        x.infolabels = true;
                    }
                }
            }

            // Part 3: polygons
            if !visited && recurse_type {
                for i in 0..old_parts {
                    let Some(style) = self
                        .part(cschem, i)
                        .and_then(|e| e.as_polygon())
                        .map(|p| p.style)
                    else {
                        continue;
                    };
                    if nonnetwork(style) {
                        continue;
                    }
                    let cpoly = (cschem, i);
                    let cpts = self.poly_points(cpoly);
                    let n = cpts.len();
                    if n == 0 {
                        continue;
                    }
                    let mut resolved: Option<G> = None;

                    // Segments against pin label positions
                    let mut cur = self.labels_head(pschem);
                    let mut guard = 0;
                    while let Some(l) = cur {
                        guard += 1;
                        if guard > self.n.lents.len() + 1 {
                            break;
                        }
                        let Some(e) = self.lent(l).cloned() else {
                            break;
                        };
                        if e.cschem != cschem || (e.cinst.is_some() && e.cinst != Some(cinst)) {
                            cur = e.next;
                            continue;
                        }
                        let lpos = self.label_pos(e.label);
                        for k in 0..end_point(n) {
                            let (a, b) = (pt(&cpts, k), pt(&cpts, k + next_point(n)));
                            if onsegment(a, b, lpos) {
                                self.join(pschem, cschem, cpoly, &mut resolved, e.g);
                            }
                        }
                        let mut cl = l;
                        if e.cinst.is_some() {
                            while let Some(nx) = self.lnext(cl) {
                                if self.lent(nx).map(|x| x.label) == Some(e.label) {
                                    cl = nx;
                                } else {
                                    break;
                                }
                            }
                        }
                        cur = self.lnext(cl);
                    }

                    // Against other network polygons
                    let mut cur = self.polys_head(pschem);
                    let mut guard = 0;
                    while let Some(p) = cur {
                        guard += 1;
                        if guard > self.n.pents.len() + 1 {
                            break;
                        }
                        let Some(e) = self.n.pents.get(p).cloned() else {
                            break;
                        };
                        cur = e.next;
                        if e.cschem != cschem || e.poly == cpoly {
                            continue;
                        }
                        let tpts = self.poly_points(e.poly);
                        let tn = tpts.len();
                        if tn == 0 {
                            continue;
                        }
                        let (tpt, tpt2) = (pt(&tpts, 0), pt(&tpts, tn - 1));
                        for k in 0..end_point(n) {
                            let (a, b) = (pt(&cpts, k), pt(&cpts, k + next_point(n)));
                            if onsegment(a, b, tpt) || onsegment(a, b, tpt2) {
                                self.join(pschem, cschem, cpoly, &mut resolved, e.g);
                            }
                        }
                        let (ep, ep2) = (pt(&cpts, 0), pt(&cpts, n - 1));
                        for k in 0..end_point(tn) {
                            let (a, b) = (pt(&tpts, k), pt(&tpts, k + next_point(tn)));
                            if onsegment(a, b, ep) || onsegment(a, b, ep2) {
                                self.join(pschem, cschem, cpoly, &mut resolved, e.g);
                            }
                        }
                    }
                    if resolved.is_none() {
                        self.set_id(newlist, nextnet);
                        nextnet += 1;
                        self.addpoly(cschem, cpoly, newlist);
                    }
                }
            }
        }
    }

    /// The "nets previously counted distinct have been connected" step of gennetlist.
    fn join(
        &mut self,
        pschem: ObjId,
        cschem: ObjId,
        cpoly: (ObjId, usize),
        resolved: &mut Option<G>,
        t: G,
    ) {
        if let Some(r) = *resolved {
            if self.mergenets(pschem, r, t) {
                *resolved = Some(t);
            }
        }
        if resolved.is_none() {
            self.addpoly(cschem, cpoly, t);
            *resolved = Some(t);
        }
    }

    // ----- gencalls ------------------------------------------------------------------

    /// `search_on_siblings`
    pub fn search_on_siblings(
        &mut self,
        cinst: InstRef,
        isib: InstRef,
        schemtop: &mut Vec<InstRef>,
        bb: (i16, i16, i16, i16),
        depth: usize,
    ) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let Some(sibling) = self.inst_obj(isib) else {
            return;
        };
        let (ipos, iscale, irot) = self.placement(isib);
        let up = |cx: &Self, pts: Vec<Point>, top: &[InstRef]| -> Vec<Point> {
            let mut v = transform_points(&pts, ipos, iscale, irot);
            for s in top.iter().rev() {
                let (p, sc, r) = cx.placement(*s);
                v = transform_points(&v, p, sc, r);
            }
            v
        };
        let st = self.schemtype(sibling);
        // The list is walked live: searchconnect may append temporary pins to this
        // same object when it also appears inside `cinst`.
        let mut cur = self.labels_head(sibling);
        let mut guard = 0;
        while let Some(l) = cur {
            guard += 1;
            if guard > self.n.lents.len() + 1 {
                break;
            }
            let Some(e) = self.lent(l).cloned() else {
                break;
            };
            let pts = up(self, vec![self.label_pos(e.label)], schemtop);
            let sn = self.subnets(e.g);
            self.searchconnect(&pts, cinst, sn, depth + 1);
            cur = self.lnext(l);
        }
        if self.symschem(sibling).is_some() || st == FUNDAMENTAL || st == TRIVIAL {
            return;
        }
        for p in self.poly_list(sibling) {
            let Some(e) = self.n.pents.get(p).cloned() else {
                continue;
            };
            let pts = up(self, self.poly_points(e.poly), schemtop);
            let sn = self.subnets(e.g);
            self.searchconnect(&pts, cinst, sn, depth + 1);
        }
        let (llx, lly, urx, ury) = bb;
        for i in 0..self.nparts(sibling) {
            if self.instance_obj_at(sibling, i).is_none() {
                continue;
            }
            let iseek = InstRef::Part(sibling, i);
            let (a, b, c, d) = self.calcinstbbox(iseek);
            let mut sb = vec![Point::new(a, b), Point::new(c, d)];
            for s in schemtop.iter().rev() {
                let (p, sc, r) = self.placement(*s);
                sb = transform_points(&sb, p, sc, r);
            }
            let (s0, s1) = (pt(&sb, 0), pt(&sb, 1));
            if llx > s1.x || urx < s0.x || lly > s1.y || ury < s0.y {
                continue;
            }
            schemtop.push(isib);
            self.search_on_siblings(cinst, iseek, schemtop, bb, depth + 1);
            schemtop.pop();
        }
    }

    /// `gencalls`
    pub fn gencalls(&mut self, thisobject: ObjId, depth: usize) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let pschem = self.pschem(thisobject);
        if self.doc.obj(pschem).is_some() {
            let on = self.onm(pschem);
            on.traversed = true;
            on.valid = true;
        }
        let npages = self.doc.pages.len();
        let mut j = 0;
        while j < npages {
            let cschem;
            if self.schemtype(pschem) != PRIMARY {
                j = npages;
                cschem = thisobject;
            } else {
                let po = self.page_inst(j).and_then(|pi| self.inst_obj(pi));
                j += 1;
                let Some(po) = po else { continue };
                if po != pschem
                    && (self.schemtype(po) != SECONDARY || self.symschem(po) != Some(pschem))
                {
                    continue;
                }
                cschem = po;
            }

            let mut i = 0;
            while i < self.nparts(cschem) {
                let Some(inst) = self.part(cschem, i).and_then(|e| e.as_instance()).cloned() else {
                    i += 1;
                    continue;
                };
                let callinst = InstRef::Part(cschem, i);
                if inst.style & INST_NONETLIST != 0 {
                    i += 1;
                    continue;
                }
                let callsymb = inst.thisobject;
                let callobj = self.symschem(callsymb).unwrap_or(callsymb);
                if callobj == pschem {
                    i += 1;
                    continue;
                }
                let cot = self.schemtype(callobj);
                if self.symschem(callsymb).is_none() && cot != FUNDAMENTAL && cot != TRIVIAL {
                    let mut cur = self.labels_head(pschem);
                    let mut guard = 0;
                    while let Some(l) = cur {
                        guard += 1;
                        if guard > self.n.lents.len() + 1 {
                            break;
                        }
                        let Some(e) = self.lent(l).cloned() else {
                            break;
                        };
                        if e.cschem != cschem || (e.cinst.is_some() && e.cinst != Some(callinst)) {
                            cur = e.next;
                            continue;
                        }
                        let pos = self.label_pos(e.label);
                        let sn = self.subnets(e.g);
                        self.searchconnect(&[pos], callinst, sn, depth + 1);
                        let mut cl = l;
                        if e.cinst.is_some() {
                            while let Some(nx) = self.lnext(cl) {
                                if self.lent(nx).map(|x| x.label) == Some(e.label) {
                                    cl = nx;
                                } else {
                                    break;
                                }
                            }
                        }
                        cur = self.lnext(cl);
                    }
                    for p in self.poly_list(pschem) {
                        let Some(e) = self.n.pents.get(p).cloned() else {
                            continue;
                        };
                        if e.cschem != cschem {
                            continue;
                        }
                        let pts = self.poly_points(e.poly);
                        let sn = self.subnets(e.g);
                        self.searchconnect(&pts, callinst, sn, depth + 1);
                    }
                    let ib = self.calcinstbbox(callinst);
                    let mut k = i + 1;
                    while k < self.nparts(cschem) {
                        if self.instance_obj_at(cschem, k).is_some() {
                            let iseek = InstRef::Part(cschem, k);
                            let sb = self.calcinstbbox(iseek);
                            if ib.0 <= sb.2 && ib.2 >= sb.0 && ib.1 <= sb.3 && ib.3 >= sb.1 {
                                let mut top = Vec::new();
                                self.search_on_siblings(callinst, iseek, &mut top, ib, depth + 1);
                            }
                        }
                        k += 1;
                    }
                }

                if !self.traversed(callobj) {
                    self.gencalls(callobj, depth + 1);
                }

                self.addcall(cschem, callobj, callinst);

                let mut locctm = Matrix::identity();
                locctm.pre_mult(inst.position, inst.scale, inst.rotation);

                let mut cur = self.labels_head(callsymb);
                let mut guard = 0;
                while let Some(l) = cur {
                    guard += 1;
                    if guard > self.n.lents.len() + 1 {
                        break;
                    }
                    let Some(e) = self.lent(l).cloned() else {
                        break;
                    };
                    if e.cschem != callsymb || (e.cinst.is_some() && e.cinst != Some(callinst)) {
                        cur = e.next;
                        continue;
                    }
                    let netto = e.g;
                    let xpos = locctm.transform(self.label_pos(e.label));
                    let netfrom = match self.pointtonet(cschem, Some(callinst), xpos) {
                        Some(g) => Some(g),
                        None => self
                            .make_tmp_pin(cschem, Some(callinst), Some(xpos), netto)
                            .map(|l| self.lg(l)),
                    };
                    if let Some(netfrom) = netfrom {
                        let nt = self.g(netto);
                        if nt.list.is_empty() && nt.id < 0 {
                            self.mergenets(pschem, netfrom, netto);
                        }
                        self.addport(callobj, netto);
                        if !self.addportcall(pschem, netfrom, netto) {
                            if self.name(callobj).contains("::dot") {
                                self.copy_bus(netto, netfrom);
                            } else {
                                let (a, b) = (self.subnets(netfrom), self.subnets(netto));
                                let (cn, on) = (self.name(cschem), self.name(callobj));
                                self.msg(format!(
                                    "Error:  attempt to connect bus size {a} in {cn} to bus size {b} in {on}"
                                ));
                            }
                        }
                    }
                    let mut cl = l;
                    if e.cinst.is_some() {
                        while let Some(nx) = self.lnext(cl) {
                            if self.lent(nx).map(|x| x.label) == Some(e.label) {
                                cl = nx;
                            } else {
                                break;
                            }
                        }
                    }
                    cur = self.lnext(cl);
                }

                if let Some(&head) = self.on(pschem).and_then(|x| x.calls.first()) {
                    let noports = self.call(head).is_some_and(|c| c.ports.is_empty());
                    if noports && !self.doc.obj(pschem).is_some_and(|x| x.infolabels) {
                        self.removecall(pschem, head);
                    }
                }
                i += 1;
            }
        }
    }

    /// `searchconnect`
    pub fn searchconnect(
        &mut self,
        points: &[Point],
        cinst: InstRef,
        subnets: usize,
        depth: usize,
    ) -> usize {
        let _ = subnets;
        if depth > DEPTH_LIMIT {
            return 0;
        }
        let Some(cobj) = self.inst_obj(cinst) else {
            return 0;
        };
        let (p, s, r) = self.placement(cinst);
        let tmppts = inv_transform_points(points, p, s, r);
        let number = tmppts.len();
        let mut found = 0usize;

        let mut i = 0;
        while i < self.nparts(cobj) {
            if let Some(tobj) = self.instance_obj_at(cobj, i) {
                if self.symschem(tobj).is_none() {
                    let t = self.schemtype(tobj);
                    if t != FUNDAMENTAL && t != TRIVIAL {
                        found +=
                            self.searchconnect(&tmppts, InstRef::Part(cobj, i), subnets, depth + 1);
                    }
                }
            }
            i += 1;
        }

        for k in 0..end_point(number) {
            let endpt = pt(&tmppts, k);
            let endpt2 = pt(&tmppts, k + next_point(number));
            let mut i = 0;
            while i < self.nparts(cobj) {
                let Some(tobj) = self.instance_obj_at(cobj, i) else {
                    i += 1;
                    continue;
                };
                let tinst = InstRef::Part(cobj, i);
                let (tp, ts, tr) = self.placement(tinst);
                for l in self.label_list(tobj) {
                    let Some(e) = self.lent(l).cloned() else {
                        continue;
                    };
                    let op = pt(&transform_points(&[self.label_pos(e.label)], tp, ts, tr), 0);
                    if onsegment(endpt2, endpt, op) {
                        self.make_tmp_pin(cobj, Some(cinst), Some(op), e.g);
                        found += self.subnets(e.g).max(1);
                        break;
                    }
                }
                i += 1;
            }
            for pp in self.poly_list(cobj) {
                let Some(e) = self.n.pents.get(pp).cloned() else {
                    continue;
                };
                let tpts = self.poly_points(e.poly);
                let Some(&last) = tpts.last() else { continue };
                let first = pt(&tpts, 0);
                let mut pinpt = None;
                if onsegment(endpt2, endpt, first) {
                    pinpt = Some(first);
                }
                if onsegment(endpt2, endpt, last) {
                    pinpt = Some(last);
                }
                if pinpt.is_some() {
                    self.make_tmp_pin(cobj, Some(cinst), pinpt, e.g);
                    found += self.subnets(e.g).max(1);
                }
            }
        }

        let endpt = pt(&tmppts, 0);
        let endpt2 = pt(&tmppts, end_point(number).saturating_sub(1));
        for pp in self.poly_list(cobj) {
            let Some(e) = self.n.pents.get(pp).cloned() else {
                continue;
            };
            let tpts = self.poly_points(e.poly);
            let tn = tpts.len();
            for k in 0..end_point(tn) {
                let (a, b) = (pt(&tpts, k), pt(&tpts, k + next_point(tn)));
                let mut pinpt = None;
                if onsegment(b, a, endpt) {
                    pinpt = Some(endpt);
                }
                if onsegment(b, a, endpt2) {
                    pinpt = Some(endpt2);
                }
                if pinpt.is_some() {
                    self.make_tmp_pin(cobj, Some(cinst), pinpt, e.g);
                    found += self.subnets(e.g).max(1);
                }
            }
        }
        found
    }

    // ----- temporary pins ------------------------------------------------------------

    /// `new_tmp_pin`: add a temporary (font-less) pin label to `cschem` and its netlist.
    pub fn new_tmp_pin(
        &mut self,
        cschem: ObjId,
        pinpt: Option<Point>,
        pinstring: Option<Vec<u8>>,
        prefix: &[u8],
        netlist: G,
    ) -> Option<usize> {
        let Some(pinpt) = pinpt else {
            self.msg("NULL label location!");
            return None;
        };
        let text = match pinstring {
            Some(s) => s,
            None => {
                let g = self.g(netlist);
                textprintnet(prefix, &g, self.doc.buschar)
            }
        };
        let lab = Label {
            position: pinpt,
            rotation: 0.0,
            scale: 1.0,
            anchor: 0,
            pin: LOCAL,
            string: vec![StringPart::Text(text)],
        };
        let idx = {
            let o = self.doc.obj_mut(cschem)?;
            o.parts.push(Element::new(DEFAULTCOLOR, Kind::Label(lab)));
            o.parts.len() - 1
        };
        let g = self.addpin(cschem, None, LabRef::Obj(cschem, idx), netlist)?;
        self.n.lents.iter().rposition(|e| e.g == g).filter(|&l| {
            self.lent(l)
                .is_some_and(|e| e.label == LabRef::Obj(cschem, idx))
        })
    }

    /// `new_global_pin` + list entry: a copy of the label text with parameter values.
    fn new_global_pin(&mut self, clab: LabRef, cinst: Option<InstRef>) -> LabRef {
        let s = self.resolve_label(clab, cinst);
        self.n.globals.push(GlobalLabel { string: s });
        LabRef::Global(self.n.globals.len() - 1)
    }

    /// `make_tmp_pin`: returns the label entry.
    pub fn make_tmp_pin(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        pinpt: Option<Point>,
        sublist: G,
    ) -> Option<usize> {
        let _ = sublist;
        let pschem = self.pschem(cschem);
        let mut pinstring = None;
        let pp = pinpt.unwrap_or_default();
        let netlist = match self.pointtonet(cschem, cinst, pp) {
            None => {
                let id = self.netmax(pschem) + 1;
                self.newg(GList::net(id))
            }
            Some(nl) => {
                let mut cur = self.labels_head(pschem);
                let mut guard = 0;
                while let Some(l) = cur {
                    guard += 1;
                    if guard > self.n.lents.len() + 1 {
                        break;
                    }
                    let Some(e) = self.lent(l).cloned() else {
                        break;
                    };
                    if e.cschem != cschem || (e.cinst.is_some() && e.cinst != cinst) {
                        cur = e.next;
                        continue;
                    }
                    if self.match_buses(nl, e.g, MATCH_EXACT) {
                        if proximity(self.label_pos(e.label), pp) {
                            return Some(l);
                        } else if let Some(StringPart::Text(t)) = self.label_str(e.label).first() {
                            pinstring = Some(t.clone());
                        }
                    }
                    let mut cl = l;
                    if e.cinst.is_some() {
                        while let Some(nx) = self.lnext(cl) {
                            if self.lent(nx).map(|x| x.label) == Some(e.label) {
                                cl = nx;
                            } else {
                                break;
                            }
                        }
                    }
                    cur = self.lnext(cl);
                }
                nl
            }
        };
        self.new_tmp_pin(cschem, pinpt, pinstring, b"ext", netlist)
    }

    // ----- list maintenance ----------------------------------------------------------

    /// `addpoly`
    pub fn addpoly(&mut self, cschem: ObjId, poly: (ObjId, usize), netlist: G) -> Option<G> {
        let pschem = self.pschem(cschem);
        for p in self.poly_list(pschem) {
            let Some(e) = self.n.pents.get(p).cloned() else {
                continue;
            };
            if e.poly == poly {
                if !self.match_buses(e.g, netlist, MATCH_EXACT) {
                    self.msg("addpoly:  Error in bus assignment");
                    return None;
                }
                return Some(e.g);
            }
        }
        let g = self.g(netlist);
        let g = self.newg(g);
        let head = self.polys_head(pschem);
        self.n.pents.push(PEntry {
            g,
            cschem,
            poly,
            next: head,
        });
        let id = self.n.pents.len() - 1;
        self.onm(pschem).polygons = Some(id);
        Some(g)
    }

    /// `addpin`: returns the label entry's net record.
    pub fn addpin(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        pin: LabRef,
        netlist: G,
    ) -> Option<G> {
        let pschem = self.pschem(cschem);
        let mut lastlabel: Option<usize> = None;
        let mut srch = self.labels_head(pschem);
        let mut guard = 0;
        while let Some(s) = srch {
            guard += 1;
            if guard > self.n.lents.len() + 1 {
                break;
            }
            let Some(e) = self.lent(s).cloned() else {
                break;
            };
            if e.label == pin {
                if !self.match_buses(netlist, e.g, MATCH_EXACT) {
                    if e.cinst == cinst {
                        self.msg("addpin: Error in bus assignment");
                        return None;
                    }
                } else if e.cinst.is_none() {
                    return Some(e.g);
                }
                break;
            }
            lastlabel = Some(s);
            srch = e.next;
        }
        let g = self.g(netlist);
        let g = self.newg(g);
        if cinst.is_none() && lastlabel.is_some() {
            while let Some(s) = srch {
                if self.lent(s).map(|e| e.label) != Some(pin) {
                    break;
                }
                lastlabel = Some(s);
                srch = self.lnext(s);
            }
        }
        self.n.lents.push(LEntry {
            g,
            cschem,
            cinst,
            label: pin,
            next: None,
        });
        let id = self.n.lents.len() - 1;
        match lastlabel {
            Some(last) => {
                if let Some(e) = self.n.lents.get_mut(id) {
                    e.next = srch;
                }
                if let Some(e) = self.n.lents.get_mut(last) {
                    e.next = Some(id);
                }
            }
            None => {
                let head = self.labels_head(pschem);
                if let Some(e) = self.n.lents.get_mut(id) {
                    e.next = head;
                }
                self.onm(pschem).labels = Some(id);
            }
        }
        Some(g)
    }

    /// `addglobalpin`
    pub fn addglobalpin(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        pin: LabRef,
        netlist: G,
    ) -> Option<G> {
        let Some(ci) = cinst else {
            self.msg("Error:  Global pin does not have an associated instance!");
            return None;
        };
        let mut lastlabel: Option<usize> = None;
        let mut srch = self.n.global_labels;
        let mut guard = 0;
        while let Some(s) = srch {
            guard += 1;
            if guard > self.n.lents.len() + 1 {
                break;
            }
            let Some(e) = self.lent(s).cloned() else {
                break;
            };
            if e.label == pin {
                if !self.match_buses(netlist, e.g, MATCH_EXACT) {
                    if e.cinst == cinst {
                        self.msg("addglobalpin: Error in bus assignment");
                        return None;
                    }
                } else if e.cinst.is_none() {
                    return Some(e.g);
                }
                break;
            }
            lastlabel = Some(s);
            srch = e.next;
        }
        let label = self.new_global_pin(pin, Some(ci));
        self.push_global_entry(cschem, cinst, label, netlist, lastlabel, srch)
    }

    /// Link a new global label entry (shared by `addglobalpin` and writepcb's implicit
    /// globals).
    pub fn push_global_entry(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        label: LabRef,
        netlist: G,
        lastlabel: Option<usize>,
        srch: Option<usize>,
    ) -> Option<G> {
        let g = self.g(netlist);
        let g = self.newg(g);
        self.n.lents.push(LEntry {
            g,
            cschem,
            cinst,
            label,
            next: None,
        });
        let id = self.n.lents.len() - 1;
        match lastlabel {
            Some(last) => {
                if let Some(e) = self.n.lents.get_mut(id) {
                    e.next = srch;
                }
                if let Some(e) = self.n.lents.get_mut(last) {
                    e.next = Some(id);
                }
            }
            None => {
                let head = self.n.global_labels;
                if let Some(e) = self.n.lents.get_mut(id) {
                    e.next = head;
                }
                self.n.global_labels = Some(id);
            }
        }
        Some(g)
    }

    /// `addglobalpin` for a label that is not in any object (writepcb's `templabel`):
    /// the text is copied verbatim.
    pub fn addglobalpin_text(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        text: Vec<u8>,
        netlist: G,
    ) {
        if cinst.is_none() {
            self.msg("Error:  Global pin does not have an associated instance!");
            return;
        }
        // A stack label never equals a listed label, so the search ends at the tail.
        let all = self.walk_labels(self.n.global_labels);
        let last = all.last().copied();
        self.n.globals.push(GlobalLabel {
            string: vec![StringPart::Text(text)],
        });
        let label = LabRef::Global(self.n.globals.len() - 1);
        self.push_global_entry(cschem, cinst, label, netlist, last, None);
    }

    /// `addcall`
    pub fn addcall(&mut self, cschem: ObjId, callobj: ObjId, callinst: InstRef) {
        let pschem = self.pschem(cschem);
        self.n.calls.push(Call {
            cschem: Some(cschem),
            callinst,
            callobj,
            devname: None,
            devindex: -1,
            ports: Vec::new(),
        });
        let id = self.n.calls.len() - 1;
        self.onm(pschem).calls.insert(0, id);
    }

    /// `removecall`
    pub fn removecall(&mut self, cschem: ObjId, call: usize) {
        let on = self.onm(cschem);
        match on.calls.iter().position(|&c| c == call) {
            Some(i) => {
                on.calls.remove(i);
            }
            None => self.msg("Error in removecall():  Call does not exist!"),
        }
    }

    /// `addport`
    pub fn addport(&mut self, cschem: ObjId, netto: G) {
        let nt = self.g(netto);
        let n = nt.subnets().max(1);
        let mut portid = 0;
        for lbus in 0..n {
            let netid = nt.netid_at(lbus);
            let mut duplicate = false;
            for sp in self.ports(cschem) {
                if sp.netid != netid {
                    if sp.portid > portid {
                        portid = sp.portid;
                    }
                } else {
                    duplicate = true;
                }
            }
            if !duplicate {
                portid += 1;
                self.onm(cschem).ports.insert(0, Port { portid, netid });
            }
        }
    }

    /// `addportcall`
    pub fn addportcall(&mut self, cschem: ObjId, netfrom: G, netto: G) -> bool {
        let Some(&ccall) = self.on(cschem).and_then(|x| x.calls.first()) else {
            return true;
        };
        let Some(instobj) = self.call(ccall).map(|c| c.callobj) else {
            return true;
        };
        let (sf, sto) = (self.subnets(netfrom), self.subnets(netto));
        if sf != sto {
            if sf == 0 {
                self.promote_net(cschem, netfrom, sto);
            } else if sf != 1 || sto != 0 {
                return false;
            }
        }
        let nsub = self.subnets(netfrom);
        let iters = nsub.max(1);
        for lbus in 0..iters {
            let nf = self.g(netfrom);
            let netid_from;
            let subnet_from;
            let subnet_other;
            if nf.list.is_empty() {
                netid_from = nf.id;
                subnet_from = self.newg(GList::net(netid_from));
                subnet_other = self.newg(GList::net(0));
            } else {
                let sb = nf.list.get(lbus).copied().unwrap_or_default();
                netid_from = sb.netid;
                subnet_from = self.newg(GList {
                    id: 0,
                    list: vec![sb],
                });
                subnet_other = self.newg(GList {
                    id: 0,
                    list: vec![Bus {
                        netid: 0,
                        subnetid: lbus as i32,
                    }],
                });
            }
            let netid_to = self.g(netto).netid_at(lbus);
            for seek in self.ports(instobj) {
                if seek.netid != netid_to {
                    continue;
                }
                let mut duplicate = false;
                let ncp = self.call(ccall).map(|c| c.ports.len()).unwrap_or(0);
                for spi in 0..ncp {
                    let Some(sp) = self.call(ccall).and_then(|c| c.ports.get(spi)).copied() else {
                        break;
                    };
                    if sp.portid != seek.portid {
                        continue;
                    }
                    if sp.netid != netid_from {
                        if nf.list.is_empty() {
                            self.set_id(subnet_other, sp.netid);
                        } else {
                            let sn = self.getsubnet(sp.netid, cschem);
                            if let Some(g) = self.gm(subnet_other) {
                                if let Some(b) = g.list.first_mut() {
                                    b.netid = sp.netid;
                                    b.subnetid = sn;
                                }
                            }
                        }
                        if !self.mergenets(cschem, subnet_other, subnet_from) {
                            if !self.mergenets(cschem, subnet_from, subnet_other) {
                                continue;
                            }
                            let so = self.g(subnet_other);
                            if let Some(g) = self.gm(subnet_from) {
                                if g.list.is_empty() {
                                    g.id = so.cid();
                                } else if let (Some(b), Some(ob)) =
                                    (g.list.first_mut(), so.list.first())
                                {
                                    *b = *ob;
                                }
                            }
                        }
                    }
                    duplicate = true;
                }
                if !duplicate {
                    if let Some(c) = self.callm(ccall) {
                        c.ports.insert(
                            0,
                            Port {
                                portid: seek.portid,
                                netid: netid_from,
                            },
                        );
                    }
                }
                break;
            }
        }
        true
    }

    /// `promote_net`
    pub fn promote_net(&mut self, cschem: ObjId, netfrom: G, subnets: usize) {
        let nf = self.g(netfrom);
        if nf.subnets() == subnets {
            return;
        }
        if nf.subnets() != 0 {
            self.msg("Attempt to change the size of a bus!");
            return;
        }
        let netid = nf.id;
        let mut firstid = 0;
        if subnets > 1 {
            for c in self.call_ids(cschem) {
                if self
                    .call(c)
                    .is_some_and(|c| c.ports.iter().any(|p| p.netid == netid))
                {
                    self.msg(
                        "Cannot promote net to bus: Net already connected to single-wire port",
                    );
                    return;
                }
            }
            firstid = self.netmax(cschem) + 1;
        }
        let mk = |lbus: usize| Bus {
            netid: if lbus == 0 {
                netid
            } else {
                firstid + lbus as i32
            },
            subnetid: lbus as i32,
        };
        let mut netref = None;
        for p in self.poly_list(cschem) {
            let g = self.pg(p);
            if let Some(x) = self.gm(g) {
                if x.list.is_empty() && x.id == netid {
                    x.list = (0..subnets).map(mk).collect();
                    netref = Some(g);
                }
            }
        }
        let mut foundlabel = false;
        for l in self.label_list(cschem) {
            let g = self.lg(l);
            if let Some(x) = self.gm(g) {
                if x.list.is_empty() && x.id == netid {
                    x.list = (0..subnets).map(mk).collect();
                    netref = Some(g);
                    foundlabel = true;
                }
            }
        }
        if !foundlabel {
            let pinpos = self.net_to_position(netid, cschem);
            let nr = match netref {
                Some(g) => g,
                None => self.newg(GList::net(netid)),
            };
            self.new_tmp_pin(cschem, pinpos, None, b"int", nr);
        }
    }

    /// `mergenetlist`
    fn mergenetlist(&mut self, cschem: ObjId, testlist: G, orignet: G, newnet: G) -> bool {
        let mut rval = false;
        let osubs = self.subnets(orignet);
        let mut obus = 0;
        loop {
            let og = self.g(orignet);
            let (onetid, osub) = if og.list.is_empty() {
                (og.id, -1)
            } else {
                let b = og.list.get(obus).copied().unwrap_or_default();
                (b.netid, b.subnetid)
            };
            let ng = self.g(newnet);
            let (nnetid, nsub) = if ng.list.is_empty() {
                (ng.id, -1)
            } else {
                let b = ng.list.get(obus).copied().unwrap_or_default();
                (b.netid, b.subnetid)
            };
            let tg = self.g(testlist);
            if tg.list.is_empty() && tg.id == onetid {
                if og.list.is_empty() {
                    self.set_id(testlist, nnetid);
                    return true;
                } else {
                    if let Some(t) = self.gm(testlist) {
                        t.list = vec![Bus {
                            netid: nnetid,
                            subnetid: nsub,
                        }];
                    }
                    return true;
                }
            }
            let tn = self.subnets(testlist);
            for tbus in 0..tn {
                let sb = self.g(testlist).list.get(tbus).copied().unwrap_or_default();
                if sb.netid != onetid {
                    continue;
                }
                if sb.subnetid == osub {
                    if let Some(b) = self.gm(testlist).and_then(|t| t.list.get_mut(tbus)) {
                        b.netid = nnetid;
                        b.subnetid = nsub;
                    }
                    rval = true;
                } else {
                    match self.net_to_label(nnetid, cschem) {
                        None => {
                            self.msg("Warning: isolated subnet?");
                            if let Some(b) = self.gm(testlist).and_then(|t| t.list.get_mut(tbus)) {
                                b.netid = nnetid;
                            }
                            return true;
                        }
                        Some(blab) => {
                            if !self.label_font_first(blab) {
                                if let Some(b) =
                                    self.gm(testlist).and_then(|t| t.list.get_mut(tbus))
                                {
                                    b.netid = nnetid;
                                    b.subnetid = nsub;
                                }
                                rval = true;
                                self.msg("Warning: Unexpected subnet value in mergenetlist!");
                            }
                        }
                    }
                }
            }
            obus += 1;
            if obus >= osubs {
                break;
            }
        }
        rval
    }

    /// `netmerge`
    pub fn netmerge(&mut self, cschem: ObjId, orignet: G, newnet: G) -> bool {
        if self.match_buses(orignet, newnet, MATCH_EXACT) {
            return true;
        }
        let (og, ng) = (self.g(orignet), self.g(newnet));
        if og.list.is_empty() && ng.list.is_empty() && og.id < 0 && ng.id > 0 {
            self.set_id(orignet, ng.id);
            self.set_id(newnet, og.id);
        }
        if !self.match_buses(orignet, newnet, MATCH_SUBNETS) {
            let mut can = false;
            if self.match_buses(orignet, newnet, MATCH_SIZE) {
                let nb = self.g(orignet).netid_at(0);
                if let Some(nlab) = self.net_to_label(nb, cschem) {
                    if !self.label_font_first(nlab) {
                        can = true;
                    }
                }
            } else {
                self.msg("netmerge warning: non-matching bus subnets touching.");
            }
            if !can {
                return false;
            }
        }
        let (og, ng) = (self.g(orignet), self.g(newnet));
        if og.subnets() == 1 && ng.subnets() == 0 {
            let sub = og.list.first().map(|b| b.subnetid).unwrap_or(0);
            if let Some(x) = self.gm(newnet) {
                x.list = vec![Bus {
                    netid: ng.id,
                    subnetid: sub,
                }];
            }
        }
        let save = self.g(orignet);
        let savenet = self.newg(save.clone());
        let mut rval = false;
        for p in self.poly_list(cschem) {
            let g = self.pg(p);
            if self.mergenetlist(cschem, g, savenet, newnet) {
                rval = true;
            }
        }
        let buschar = self.doc.buschar;
        for l in self.label_list(cschem) {
            let Some(e) = self.lent(l).cloned() else {
                continue;
            };
            if self.mergenetlist(cschem, e.g, savenet, newnet) {
                rval = true;
                if !self.label_font_first(e.label) {
                    if let Some(newtext) = self.temp_text(e.label) {
                        let pin = rxc_model::cfmt::scan_int(&newtext, 3).map(|v| v.value);
                        if pin.is_some() && pin == Some(save.cid()) {
                            let pre: Vec<u8> = newtext.iter().take(3).copied().collect();
                            let ng = self.g(newnet);
                            self.set_temp_text(e.label, textprintnet(&pre, &ng, buschar));
                        }
                    }
                }
            }
        }
        if rval {
            let ng = self.g(newnet);
            for c in self.call_ids(cschem) {
                if let Some(call) = self.callm(c) {
                    for port in call.ports.iter_mut() {
                        if ng.list.is_empty() {
                            if port.netid == save.cid() {
                                port.netid = ng.id;
                            }
                        } else {
                            for (i, nb) in ng.list.iter().enumerate() {
                                if let Some(ob) = save.list.get(i) {
                                    if port.netid == ob.netid {
                                        port.netid = nb.netid;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        rval
    }

    /// `mergenets`
    pub fn mergenets(&mut self, cschem: ObjId, orignet: G, newnet: G) -> bool {
        let mut merged = false;
        if let Some(ss) = self.symschem(cschem) {
            merged = self.netmerge(ss, orignet, newnet);
        }
        if self.netmerge(cschem, orignet, newnet) {
            merged = true;
        }
        merged
    }

    // ----- lookups -------------------------------------------------------------------

    /// `pointtonet`
    pub fn pointtonet(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        testpoint: Point,
    ) -> Option<G> {
        let pschem = self.pschem(cschem);
        let mut cur = self.labels_head(pschem);
        let mut guard = 0;
        while let Some(l) = cur {
            guard += 1;
            if guard > self.n.lents.len() + 1 {
                break;
            }
            let Some(e) = self.lent(l).cloned() else {
                break;
            };
            if e.cschem != cschem || (e.cinst.is_some() && e.cinst != cinst) {
                cur = e.next;
                continue;
            }
            if proximity(self.label_pos(e.label), testpoint) {
                return Some(e.g);
            }
            let mut cl = l;
            if e.cinst.is_some() {
                while let Some(nx) = self.lnext(cl) {
                    if self.lent(nx).map(|x| x.label) == Some(e.label) {
                        cl = nx;
                    } else {
                        break;
                    }
                }
            }
            cur = self.lnext(cl);
        }
        let mut preturn: Option<G> = None;
        for p in self.poly_list(pschem) {
            let Some(e) = self.n.pents.get(p).cloned() else {
                continue;
            };
            if e.cschem != cschem {
                continue;
            }
            let pts = self.poly_points(e.poly);
            let n = pts.len();
            for k in 0..end_point(n) {
                if onsegment(pt(&pts, k), pt(&pts, k + next_point(n)), testpoint) {
                    match preturn {
                        None => preturn = Some(e.g),
                        Some(pr) => {
                            self.mergenets(pschem, e.g, pr);
                        }
                    }
                }
            }
        }
        preturn
    }

    /// `pintonet`
    pub fn pintonet(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        testpin: LabRef,
    ) -> Option<G> {
        let list = if self.label_pin(testpin) == GLOBAL {
            self.walk_labels(self.n.global_labels)
        } else {
            self.label_list(cschem)
        };
        let tr = self.resolve_label(testpin, cinst);
        let mut netlist: Option<Vec<Bus>> = None;
        let mut tmplist: Option<G> = None;
        for l in list {
            let Some(e) = self.lent(l).cloned() else {
                continue;
            };
            let sr = self.resolve_label(e.label, cinst);
            if self.stringcomprelaxed(&sr, &tr) != 0 {
                continue;
            }
            if self.subnets(e.g) == 0 {
                return Some(e.g);
            }
            tmplist = self.break_up_bus(testpin, cinst, e.g);
            if let Some(t) = tmplist {
                let tl = self.g(t).list;
                let nl = netlist.get_or_insert_with(|| tl.clone());
                let mut matched = 0;
                let mut tl2 = tl.clone();
                for lbus in 0..tl.len() {
                    let tb = tl2.get(lbus).copied().unwrap_or_default();
                    if let Some(sb) = nl.get_mut(lbus) {
                        if sb.netid == 0 {
                            sb.netid = tb.netid;
                        } else if tb.netid == 0 {
                            if let Some(x) = tl2.get_mut(lbus) {
                                x.netid = sb.netid;
                            }
                        }
                        if sb.netid != 0 {
                            matched += 1;
                        }
                    }
                }
                if let Some(g) = self.gm(t) {
                    g.list = tl2;
                }
                if matched == nl.len() {
                    return Some(t);
                }
            }
        }
        if netlist.as_ref().is_some_and(|v| !v.is_empty()) {
            return tmplist;
        }
        None
    }

    /// `nametonet`
    pub fn nametonet(
        &mut self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        netname: &[u8],
    ) -> Option<G> {
        let ns = vec![StringPart::Text(netname.to_vec())];
        let mut all = self.label_list(cschem);
        all.extend(self.walk_labels(self.n.global_labels));
        for l in all {
            let Some(e) = self.lent(l).cloned() else {
                continue;
            };
            let sr = self.resolve_label(e.label, cinst);
            if self.stringcomprelaxed(&sr, &ns) == 0 {
                return Some(e.g);
            }
        }
        None
    }

    // ----- creation and destruction --------------------------------------------------

    /// `createnets`
    pub fn createnets(&mut self, thisinst: InstRef, quiet: bool) {
        let Some(mut thisobject) = self.inst_obj(thisinst) else {
            return;
        };
        if !self.setobjecttype(thisobject) {
            match (self.schemtype(thisobject), self.symschem(thisobject)) {
                (SYMBOL, Some(s)) => thisobject = s,
                _ => {
                    if !quiet {
                        self.msg("Error:  attempt to generate netlist for a symbol.");
                    }
                    return;
                }
            }
        }
        self.gennetlist(thisinst, 0);
        self.gencalls(thisobject, 0);
        self.cleartraversed(thisobject);
        self.resolve_devnames(thisobject, 0);
    }

    /// `destroynets`
    pub fn destroynets(&mut self, thisobject: ObjId) {
        let pschem = self.pschem(thisobject);
        self.freetemplabels(pschem, 0);
        self.freenets(pschem, 0);
        self.n.global_labels = None;
        self.n.globals.clear();
    }

    /// `freetemplabels`
    fn freetemplabels(&mut self, cschem: ObjId, depth: usize) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let mut i = 0;
        while i < self.nparts(cschem) {
            if let Some(tobj) = self.instance_obj_at(cschem, i) {
                let ss = self.symschem(tobj);
                let callobj = ss.unwrap_or(tobj);
                if callobj != cschem {
                    self.freetemplabels(callobj, depth + 1);
                }
                if ss.is_some() {
                    self.freetemplabels(tobj, depth + 1);
                }
            } else if let Some(l) = self.part(cschem, i).and_then(|e| e.as_label()) {
                if !l.string.is_empty() && !font_first(&l.string) {
                    if let Some(o) = self.doc.obj_mut(cschem) {
                        o.parts.remove(i);
                    }
                    continue;
                }
            }
            i += 1;
        }
    }

    /// `freenets`
    fn freenets(&mut self, cschem: ObjId, depth: usize) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let st = self.schemtype(cschem);
        if st == PRIMARY || st == SECONDARY || (st == SYMBOL && self.symschem(cschem).is_none()) {
            for i in 0..self.nparts(cschem) {
                if let Some(tobj) = self.instance_obj_at(cschem, i) {
                    let ss = self.symschem(tobj);
                    let callobj = ss.unwrap_or(tobj);
                    if callobj != cschem {
                        self.freenets(callobj, depth + 1);
                    }
                    if ss.is_some() {
                        self.freenets(tobj, depth + 1);
                    }
                }
            }
        }
        let on = self.onm(cschem);
        on.calls.clear();
        on.ports.clear();
        on.labels = None;
        on.polygons = None;
        on.traversed = false;
        on.valid = false;
    }

    /// `cleartraversed`: false if the hierarchy is too deep (recursion).
    pub fn cleartraversed(&mut self, cschem: ObjId) -> bool {
        self.cleartraversed_level(cschem, 0)
    }

    fn cleartraversed_level(&mut self, cschem: ObjId, level: usize) -> bool {
        let pschem = self.pschem(cschem);
        if level == HIERARCHY_LIMIT {
            return false;
        }
        for i in 0..self.nparts(pschem) {
            if let Some(tobj) = self.instance_obj_at(pschem, i) {
                let callobj = self.symschem(tobj).unwrap_or(tobj);
                if callobj != pschem && !self.cleartraversed_level(callobj, level + 1) {
                    return false;
                }
            }
        }
        self.set_traversed(pschem, false);
        true
    }

    /// `checkvalid`: false if any part of the netlist is invalid.
    pub fn checkvalid(&self, cschem: ObjId, depth: usize) -> bool {
        if self.schemtype(cschem) == NONETWORK {
            return true;
        }
        if depth > DEPTH_LIMIT {
            return false;
        }
        let pschem = self.pschem(cschem);
        if !self.valid(pschem) {
            return false;
        }
        for i in 0..self.nparts(pschem) {
            if let Some(tobj) = self.instance_obj_at(pschem, i) {
                let ss = self.symschem(tobj);
                let callobj = ss.unwrap_or(tobj);
                if callobj == pschem {
                    continue;
                }
                if ss.is_some()
                    && self.labels_head(tobj).is_none()
                    && self.polys_head(tobj).is_none()
                    && !self.valid(tobj)
                {
                    return false;
                }
                if !self.checkvalid(callobj, depth + 1) {
                    return false;
                }
            }
        }
        true
    }

    /// `updatenets`: -1 recursion error, 0 no netlist, 1 ok.
    pub fn updatenets(&mut self, uinst: InstRef, quiet: bool) -> i32 {
        let Some(uobj) = self.inst_obj(uinst) else {
            return 0;
        };
        let (thisobject, thisinst) = match self.symschem(uobj) {
            Some(s) if self.schemtype(uobj) != PRIMARY => {
                let pi = self.doc.is_page(s).map(InstRef::Page);
                (s, pi)
            }
            _ => (uobj, Some(uinst)),
        };
        if !self.checkvalid(thisobject, 0) {
            if !self.cleartraversed(thisobject) {
                self.msg("Netlist error:  Check for recursion in circuit!");
                return -1;
            }
            self.destroynets(thisobject);
            if let Some(ti) = thisinst {
                self.createnets(ti, quiet);
            }
        }
        if self.labels_head(thisobject).is_none() && self.polys_head(thisobject).is_none() {
            if !quiet {
                let n = self.name(thisobject);
                self.msg(format!("Netlist error:  No netlist elements in object {n}"));
            }
            return 0;
        }
        1
    }
}

/// `nonnetwork`: polygons that are not wires.
pub fn nonnetwork(style: u16) -> bool {
    if style & UNCLOSED == 0 {
        return true;
    }
    style & (DASHED | DOTTED | FILLSOLID | BBOX) != 0
}

/// Point `i` of a list, or the origin.
pub fn pt(v: &[Point], i: usize) -> Point {
    v.get(i).copied().unwrap_or_default()
}
