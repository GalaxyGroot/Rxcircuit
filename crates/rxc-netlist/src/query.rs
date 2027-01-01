// SPDX-License-Identifier: MIT
// Ported from xcircuit src/netlist.c (tclparseinfo, tclglobals, tclhierarchy, tcltoplevel, getnexthier, GetHierarchy, NameToPinLocation, HierNameToObject, unnumber, NetToPosition), src/tclxcircuit.c (xctcl_netlist: get, select, position, parse, autonumber)
//! The netlist queries of the Tcl `netlist` command.
//!
//! These run on the netlister state kept by [`Netlister`] (the C program keeps it in
//! its objects). Values meant for Tcl are returned as [`NVal`] trees; the script layer
//! renders label strings and instance handles.

use crate::connect::DEPTH_LIMIT;
use crate::index::Found;
use crate::state::*;
use crate::strings::*;
use rxc_model::params::{evaluate_raw, ExprEval, ParamCtx};
use rxc_model::*;
use std::collections::HashSet;

/// A Tcl value built by the netlister.
#[derive(Clone, Debug, PartialEq)]
pub enum NVal {
    Str(String),
    Int(i64),
    Double(f64),
    /// A label string (`TclGetStringParts`).
    Parts(Vec<StringPart>),
    /// An instance handle (`Tcl_NewHandleObj(inst)`).
    Inst(InstRef),
    List(Vec<NVal>),
}

fn s(v: &str) -> NVal {
    NVal::Str(v.to_string())
}

/// Elements of a net in one object (`netlist select`): label and polygon part indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetElements {
    pub labels: Vec<usize>,
    pub polygons: Vec<usize>,
}

impl Netlister {
    pub(crate) fn cx<'a>(&'a mut self, doc: &'a mut Doc, ev: &'a mut dyn ExprEval) -> Cx<'a> {
        Cx {
            doc,
            ev,
            n: self,
            found: Found::default(),
        }
    }

    /// Forget every netlist (a new netlister). Temporary pin labels left in the document
    /// are removed the next time a netlist is made.
    pub fn invalidate(&mut self) {
        *self = Netlister::new();
    }

    /// `updatenets(inst, quiet)`: -1 recursion error, 0 no netlist, 1 valid netlist.
    pub fn update(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        inst: InstRef,
        quiet: bool,
    ) -> i32 {
        self.cx(doc, ev).updatenets(inst, quiet)
    }

    /// `destroynets(obj)`
    pub fn destroy(&mut self, doc: &mut Doc, ev: &mut dyn ExprEval, obj: ObjId) {
        self.cx(doc, ev).destroynets(obj);
    }

    /// `createnets(inst, quiet)`
    pub fn create(&mut self, doc: &mut Doc, ev: &mut dyn ExprEval, inst: InstRef, quiet: bool) {
        self.cx(doc, ev).createnets(inst, quiet);
    }

    /// `checkvalid(obj)`
    pub fn is_valid(&mut self, doc: &mut Doc, ev: &mut dyn ExprEval, obj: ObjId) -> bool {
        self.cx(doc, ev).checkvalid(obj, 0)
    }

    /// Whether `obj` has netlist elements (`labels != NULL || polygons != NULL`).
    pub fn has_elements(&mut self, doc: &mut Doc, ev: &mut dyn ExprEval, obj: ObjId) -> bool {
        let cx = self.cx(doc, ev);
        cx.labels_head(obj).is_some() || cx.polys_head(obj).is_some()
    }

    /// `netlist make`: `globals {...} circuit {...}` for the instance `top`.
    pub fn make(&mut self, doc: &mut Doc, ev: &mut dyn ExprEval, top: InstRef) -> NVal {
        let mut cx = self.cx(doc, ev);
        let g = cx.tclglobals();
        let c = cx.tcltoplevel(top);
        NVal::List(vec![s("globals"), g, s("circuit"), c])
    }

    /// `GetHierarchy`: the hierarchical name of the push stack `stack` (the C list,
    /// most recent entry first) with `top` (the current instance) pushed on it when it
    /// is not already the most recent entry. None: no name.
    pub fn hierarchy(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        stack: &[InstRef],
        top: InstRef,
        canonical: bool,
    ) -> Option<String> {
        let mut list: Vec<InstRef> = Vec::with_capacity(stack.len() + 1);
        if let Some(&first) = stack.first() {
            if first != top {
                list.push(top);
            }
        }
        list.extend_from_slice(stack);
        let mut out: Option<Vec<u8>> = None;
        let mut cx = self.cx(doc, ev);
        cx.getnexthier(&list, &mut out, None, canonical, 0);
        out.map(|v| String::from_utf8_lossy(&v).into_owned())
    }

    /// `pointtonet(obj, inst, point)`
    pub fn net_at(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        inst: Option<InstRef>,
        p: Point,
    ) -> Option<GList> {
        let mut cx = self.cx(doc, ev);
        let g = cx.pointtonet(obj, inst, p)?;
        cx.gref(g).cloned()
    }

    /// `nametonet(obj, inst, name)`
    pub fn net_named(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        inst: Option<InstRef>,
        name: &str,
    ) -> Option<GList> {
        let mut cx = self.cx(doc, ev);
        let g = cx.nametonet(obj, inst, name.as_bytes())?;
        cx.gref(g).cloned()
    }

    /// The names of a net as `netlist get` prints them: `nettopin` in `master` with
    /// `prefix`, printed with the parameters of `inst`; one name per subnet of a bus.
    pub fn net_names(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        net: &GList,
        master: ObjId,
        prefix: &str,
        inst: Option<InstRef>,
    ) -> Vec<String> {
        let mut cx = self.cx(doc, ev);
        let buschar = cx.doc.buschar;
        let mut names = Vec::new();
        if net.list.is_empty() {
            let ppin = cx
                .nettopin(net.id, master, Some(prefix.as_bytes()))
                .unwrap_or_default();
            names.push(cx.textprint(&ppin, inst));
        } else {
            for b in &net.list {
                let ppin = cx
                    .nettopin(b.netid, master, Some(prefix.as_bytes()))
                    .unwrap_or_default();
                let t = cx.textprint(&ppin, inst);
                names.push(textprintsubnet(t, b.subnetid, buschar));
            }
        }
        names
            .into_iter()
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .collect()
    }

    /// `NetToPosition(net.id, obj)` as `netlist position` calls it (with the `net.id`
    /// member of the union, which for a bus is not a net number).
    pub fn net_position(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        net: &GList,
        obj: ObjId,
    ) -> Option<Point> {
        self.cx(doc, ev).net_to_position(net.cid(), obj)
    }

    /// The labels and wires of `obj` on `net` (`match_buses(..., MATCH_EXACT)`), as part
    /// indices of `obj`, in netlist order (`netlist select`).
    pub fn net_elements(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        net: &GList,
    ) -> NetElements {
        let mut cx = self.cx(doc, ev);
        let probe = cx.newg(net.clone());
        let mut r = NetElements::default();
        for l in cx.label_list(obj) {
            let Some(e) = cx.lent(l).copied() else {
                continue;
            };
            if cx.match_buses(e.g, probe, MATCH_EXACT) {
                if let LabRef::Obj(o, i) = e.label {
                    if o == obj && !r.labels.contains(&i) {
                        r.labels.push(i);
                    }
                }
            }
        }
        for p in cx.poly_list(obj) {
            let Some(e) = cx.n.pents.get(p).cloned() else {
                continue;
            };
            if cx.match_buses(e.g, probe, MATCH_EXACT)
                && e.poly.0 == obj
                && !r.polygons.contains(&e.poly.1)
            {
                r.polygons.push(e.poly.1);
            }
        }
        // The probe record is the last arena entry; drop it again.
        if cx.n.gl.len() == probe + 1 {
            cx.n.gl.pop();
        }
        r
    }

    /// `NameToPinLocation(inst, name)`: the position of the first pin label of the
    /// instance's object matching `name`.
    pub fn pin_location(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        inst: InstRef,
        name: &str,
    ) -> Option<Point> {
        let mut cx = self.cx(doc, ev);
        let mut obj = cx.inst_obj(inst)?;
        if cx.schemtype(obj) == SECONDARY {
            obj = cx.symschem(obj)?;
        }
        for i in 0..cx.nparts(obj) {
            let Some(l) = cx.part(obj, i).and_then(|e| e.as_label()).cloned() else {
                continue;
            };
            if l.pin != 0 && l.pin != INFO {
                let r = cx.resolve(&l.string, Some(inst));
                if textcomp(&r, name.as_bytes()) {
                    return Some(l.position);
                }
            }
        }
        None
    }

    /// `parseinfo` as `netlist parse <mode>` calls it: from the call `cfrom` makes of
    /// `master` (the calls of `cfrom` start the list), or, without `cfrom`, a local call
    /// of `master` by `inst`.
    pub fn parse(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        cfrom: Option<ObjId>,
        master: ObjId,
        inst: InstRef,
        mode: &str,
    ) -> Option<String> {
        let mut cx = self.cx(doc, ev);
        let r = match cfrom {
            Some(cf) => {
                let first = cx.call_ids(cf).first().copied();
                match first {
                    Some(c) => {
                        cx.parseinfo(Some(cf), master, c, None, mode.as_bytes(), false, true)
                    }
                    None => None,
                }
            }
            None => {
                cx.n.calls.push(Call {
                    cschem: None,
                    callinst: inst,
                    callobj: master,
                    devname: None,
                    devindex: -1,
                    ports: Vec::new(),
                });
                let c = cx.n.calls.len() - 1;
                let r = cx.parseinfo(None, master, c, None, mode.as_bytes(), false, true);
                if cx.n.calls.len() == c + 1 {
                    cx.n.calls.pop();
                }
                r
            }
        };
        r.map(|v| String::from_utf8_lossy(&v).into_owned())
    }

    /// `netlist autonumber [-forget]` on `obj` (instance `inst`).
    pub fn autonumber(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        inst: InstRef,
        forget: bool,
    ) {
        let mut cx = self.cx(doc, ev);
        if !cx.checkvalid(obj, 0) {
            cx.destroynets(obj);
            cx.createnets(inst, false);
        } else {
            cx.cleartraversed(obj);
            cx.clear_indices(obj, 0);
        }
        if forget {
            cx.cleartraversed(obj);
            cx.unnumber(obj, 0);
        } else {
            cx.cleartraversed(obj);
            cx.resolve_indices(obj, false, 0);
            cx.cleartraversed(obj);
            cx.resolve_indices(obj, true, 0);
        }
    }

    /// The call of `obj` made through instance `inst`, with its device index resolved
    /// (`netlist get` on a selected instance). None: not a circuit component.
    pub fn is_call(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        inst: InstRef,
    ) -> bool {
        let mut cx = self.cx(doc, ev);
        let call = cx
            .call_ids(obj)
            .into_iter()
            .find(|&c| cx.call(c).is_some_and(|x| x.callinst == inst));
        let Some(c) = call else { return false };
        if cx.call(c).is_some_and(|x| x.devindex == -1) {
            cx.cleartraversed(obj);
            cx.resolve_indices(obj, false, 0);
        }
        true
    }

    /// `HierNameToObject(cinst, name)`: the instances (outermost first) along the
    /// hierarchical device name `name` ("dev/dev/..." or "obj(index)/..."). `lookup` is
    /// `NameToObject`. None: not found (the message is in the document log).
    pub fn hier_name_to_insts(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        cinst: InstRef,
        name: &str,
        lookup: &dyn Fn(&Doc, &str) -> Option<ObjId>,
    ) -> Option<Vec<InstRef>> {
        let mut cx = self.cx(doc, ev);
        let cschem = cx.inst_obj(cinst)?;
        let mut curobj = if cx.schemtype(cschem) == SECONDARY {
            cx.symschem(cschem).unwrap_or(cschem)
        } else {
            cschem
        };
        if !cx.has_calls(curobj) && (cx.updatenets(cinst, false) <= 0 || !cx.has_calls(curobj)) {
            cx.msg("Error in generating netlists!");
            return None;
        }
        let mut stack = Vec::new();
        for tok in name.split('/') {
            if stack.len() > DEPTH_LIMIT {
                return None;
            }
            let (hname, mut devindex) = match tok.rfind('(') {
                Some(k) => {
                    let after = tok.get(k + 1..).unwrap_or("");
                    match scan_c_int(after) {
                        Some(v) => (tok.get(..k).unwrap_or(""), v),
                        // sscanf returned 0: keep the whole token, index 0
                        None => (tok, 0),
                    }
                }
                None => (tok, -1),
            };
            let ids = cx.call_ids(curobj);
            for &c in &ids {
                if cx.call(c).is_some_and(|x| x.devindex == -1) {
                    cx.cleartraversed(curobj);
                    cx.resolve_indices(curobj, false, 0);
                }
            }
            let newobj = lookup(cx.doc, hname);
            let mut found: Option<usize> = None;
            match newobj {
                None => {
                    for &c in &ids {
                        let Some(call) = cx.call(c).cloned() else {
                            continue;
                        };
                        let Some(dn) = call.devname else { continue };
                        if hname.as_bytes().starts_with(&dn) {
                            if devindex == -1 {
                                let rest = hname.get(dn.len()..).unwrap_or("");
                                // sscanf returns EOF (not 0) on an empty string
                                if !rest.trim_start().is_empty() {
                                    devindex = scan_c_int(rest).unwrap_or(0);
                                }
                            }
                            if call.devindex == devindex {
                                found = Some(c);
                                break;
                            }
                        }
                    }
                }
                Some(no) => {
                    found = ids.iter().copied().find(|&c| {
                        cx.call(c)
                            .is_some_and(|x| x.callobj == no && x.devindex == devindex)
                    });
                }
            }
            let Some(c) = found else {
                cx.msg(format!(
                    "object {hname} in hierarchy not found in schematic."
                ));
                return None;
            };
            let call = cx.call(c).cloned()?;
            curobj = call.callobj;
            stack.push(call.callinst);
        }
        Some(stack)
    }
}

impl Netlister {
    /// `ratsnest(inst)`: replace the wires of the schematic by point-to-point
    /// connections between the pins of its calls. New wires have `style` (the current
    /// style, made unclosed), `width` and the rat's-nest color.
    pub fn ratsnest(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        thisinst: InstRef,
        style: u16,
        width: f32,
    ) {
        let mut cx = self.cx(doc, ev);
        cx.ratsnest(thisinst, style, width);
    }
}

/// `RATSNESTCOLOR`
pub const RATSNESTCOLOR: i32 = 15;

/// Size limit of one rat's-nest wire.
const MAX_RATSNEST_POINTS: usize = 1 << 16;

/// `sscanf(s, "%d", &v)`: leading spaces, sign and digits.
fn scan_c_int(s: &str) -> Option<i32> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut k = 0;
    if matches!(b.first(), Some(b'+') | Some(b'-')) {
        k = 1;
    }
    let digits = b
        .get(k..)
        .map(|d| d.iter().take_while(|c| c.is_ascii_digit()).count())
        .unwrap_or(0);
    if digits == 0 {
        return None;
    }
    let v: i64 = t.get(..k + digits)?.parse().ok()?;
    Some(v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

impl Cx<'_> {
    /// `tclparseinfo`: the info labels of `cschem`.
    fn tclparseinfo(&self, cschem: ObjId) -> NVal {
        let mut l = Vec::new();
        for i in 0..self.nparts(cschem) {
            if let Some(lab) = self.part(cschem, i).and_then(|e| e.as_label()) {
                if lab.pin == INFO {
                    l.push(NVal::Parts(lab.string.clone()));
                }
            }
        }
        NVal::List(l)
    }

    /// `tclglobals`
    fn tclglobals(&self) -> NVal {
        let mut l = Vec::new();
        for e in self.walk_labels(self.n.global_labels) {
            let Some(ent) = self.lent(e) else { continue };
            l.push(NVal::Parts(self.label_str(ent.label).to_vec()));
            let g = self.g(ent.g);
            if g.list.is_empty() {
                l.push(NVal::Int(i64::from(g.id)));
            } else {
                for b in &g.list {
                    l.push(NVal::Int(i64::from(b.netid)));
                }
            }
        }
        NVal::List(l)
    }

    /// `tcltoplevel`
    fn tcltoplevel(&mut self, cinst: InstRef) -> NVal {
        let mut ckt = Vec::new();
        if let Some(cschem) = self.inst_obj(cinst) {
            self.cleartraversed(cschem);
            self.tclhierarchy(cschem, cinst, &mut ckt, 0);
        }
        NVal::List(ckt)
    }

    /// A parameter value as `tclhierarchy` lists it.
    fn tclparam(&mut self, cschem: ObjId, p: &OParam, cinst: InstRef) -> NVal {
        match &p.value {
            ParamValue::Int(i) => NVal::Int(i64::from(*i)),
            ParamValue::Float(f) => NVal::Double(f64::from(*f)),
            ParamValue::String(st) => NVal::Parts(st.clone()),
            ParamValue::Expr(_) => {
                let objparams = self
                    .doc
                    .obj(cschem)
                    .map(|o| o.params.clone())
                    .unwrap_or_default();
                let inst = self.inst(cinst).cloned();
                let ctx = ParamCtx {
                    objparams: &objparams,
                    inst: inst.as_ref(),
                };
                match evaluate_raw(&ctx, p, self.ev) {
                    Some((_, v)) => NVal::Str(String::from_utf8_lossy(&v).into_owned()),
                    None => NVal::Str(String::new()),
                }
            }
        }
    }

    /// The `nets` entry for `netid` (once per net).
    fn add_net(
        &mut self,
        netid: i32,
        cschem: ObjId,
        done: &mut HashSet<i32>,
        nets: &mut Vec<NVal>,
    ) {
        if netid >= 0 && done.insert(netid) {
            nets.push(NVal::Int(i64::from(netid)));
            let p = self.nettopin(netid, cschem, None).unwrap_or_default();
            nets.push(NVal::Parts(p));
        }
    }

    /// `tclhierarchy`
    fn tclhierarchy(&mut self, cschem: ObjId, cinst: InstRef, ckt: &mut Vec<NVal>, depth: usize) {
        if self.schemtype(cschem) == TRIVIAL || depth > DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if !self.traversed(call.callobj) {
                self.tclhierarchy(call.callobj, call.callinst, ckt, depth + 1);
                self.set_traversed(call.callobj, true);
            }
        }
        let mut sub = vec![
            s("name"),
            NVal::Str(self.name(cschem)),
            s("handle"),
            NVal::Inst(cinst),
        ];
        let mut nets: Vec<NVal> = Vec::new();
        let mut done: HashSet<i32> = HashSet::new();

        let ports = self.ports(cschem);
        if !ports.is_empty() {
            let mut tp = Vec::new();
            for p in ports {
                tp.push(NVal::Int(i64::from(p.portid)));
                tp.push(NVal::Int(i64::from(p.netid)));
                self.add_net(p.netid, cschem, &mut done, &mut nets);
            }
            sub.push(s("ports"));
            sub.push(NVal::List(tp));
        }

        let params = self
            .doc
            .obj(cschem)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        if !params.is_empty() {
            let mut tp = Vec::new();
            for p in &params {
                tp.push(NVal::Str(p.key.clone()));
                tp.push(self.tclparam(cschem, p, cinst));
            }
            sub.push(s("parameters"));
            sub.push(NVal::List(tp));
        }

        let calls = self.call_ids(cschem);
        if !calls.is_empty() {
            let mut tc = Vec::new();
            for c in calls {
                let Some(call) = self.call(c).cloned() else {
                    continue;
                };
                if self.schemtype(call.callobj) == TRIVIAL {
                    continue;
                }
                let mut nc = vec![s("name"), NVal::Str(self.name(call.callobj))];
                let iparams = self
                    .inst(call.callinst)
                    .map(|i| i.params.clone())
                    .unwrap_or_default();
                if !iparams.is_empty() {
                    let mut tp = Vec::new();
                    for p in &iparams {
                        tp.push(NVal::Str(p.key.clone()));
                        // The C code evaluates expressions in the caller's context.
                        tp.push(self.tclparam(cschem, p, cinst));
                    }
                    nc.push(s("parameters"));
                    nc.push(NVal::List(tp));
                }
                let oports = self.ports(call.callobj);
                if !oports.is_empty() {
                    let mut tp = Vec::new();
                    for p in oports {
                        let pnet = match call.ports.iter().find(|x| x.portid == p.portid) {
                            Some(x) => x.netid,
                            None => self.netmax(cschem).saturating_add(1),
                        };
                        tp.push(NVal::Int(i64::from(p.portid)));
                        tp.push(NVal::Int(i64::from(pnet)));
                        self.add_net(pnet, cschem, &mut done, &mut nets);
                    }
                    nc.push(s("ports"));
                    nc.push(NVal::List(tp));
                }
                tc.push(NVal::List(nc));
            }
            sub.push(s("calls"));
            sub.push(NVal::List(tc));
        }

        let mut devs = Vec::new();
        if let Some(ss) = self.symschem(cschem) {
            devs.push(self.tclparseinfo(ss));
        }
        devs.push(self.tclparseinfo(cschem));
        sub.push(s("devices"));
        sub.push(NVal::List(devs));
        sub.push(s("nets"));
        sub.push(NVal::List(nets));
        ckt.push(NVal::List(sub));
    }

    /// `getnexthier`. `stack` is the C list (most recent first).
    fn getnexthier(
        &mut self,
        stack: &[InstRef],
        hier: &mut Option<Vec<u8>>,
        callinst: Option<InstRef>,
        canonical: bool,
        depth: usize,
    ) -> bool {
        let Some((&this, rest)) = stack.split_first() else {
            return false;
        };
        if depth > DEPTH_LIMIT {
            return false;
        }
        if !rest.is_empty() {
            if !self.getnexthier(rest, hier, Some(this), canonical, depth + 1) {
                return false;
            }
        } else {
            let Some(mut topobj) = self.inst_obj(this) else {
                return false;
            };
            if self.schemtype(topobj) != PRIMARY {
                if let Some(ss) = self.symschem(topobj) {
                    topobj = ss;
                }
            }
            if !self.has_calls(topobj) {
                if self.schemtype(topobj) == FUNDAMENTAL {
                    return true;
                } else if self.updatenets(this, false) <= 0 || !self.has_calls(topobj) {
                    self.msg("Error in generating netlists!");
                    return false;
                }
            }
        }
        let Some(mut thisobj) = self.inst_obj(this) else {
            return false;
        };
        if !self.has_calls(thisobj) && self.schemtype(thisobj) != PRIMARY {
            if let Some(ss) = self.symschem(thisobj) {
                thisobj = ss;
            }
        }
        let Some(ci) = callinst else { return true };
        let ids = self.call_ids(thisobj);
        for &c in &ids {
            if self
                .call(c)
                .is_some_and(|x| x.callinst == ci && x.devindex == -1)
            {
                self.cleartraversed(thisobj);
                self.resolve_indices(thisobj, false, 0);
                break;
            }
        }
        for &c in &ids {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if call.callinst != ci {
                continue;
            }
            let oname = self
                .inst_obj(ci)
                .map(|o| self.name(o))
                .unwrap_or_default()
                .into_bytes();
            let devstr = d36a(i64::from(call.devindex)).into_bytes();
            let mut part: Vec<u8> = Vec::new();
            if canonical {
                part.extend_from_slice(&oname);
                part.push(b'(');
                part.extend_from_slice(&devstr);
                part.push(b')');
            } else {
                part.extend_from_slice(call.devname.as_deref().unwrap_or(&oname));
                part.extend_from_slice(&devstr);
            }
            // The C code appends later levels two bytes past the end of the string
            // (hierlen = strlen + 2), after its terminating NUL: only the first level
            // is ever part of the name.
            if hier.is_none() {
                *hier = Some(part);
            }
            break;
        }
        true
    }

    /// Remove part `i` of `o` and renumber every netlist reference to later parts.
    fn remove_part_fixup(&mut self, o: ObjId, i: usize) {
        if let Some(x) = self.doc.obj_mut(o) {
            if i < x.parts.len() {
                x.parts.remove(i);
            } else {
                return;
            }
        }
        let fix = |r: &mut InstRef| {
            if let InstRef::Part(po, pi) = r {
                if *po == o && *pi > i {
                    *pi -= 1;
                }
            }
        };
        for e in &mut self.n.lents {
            if let LabRef::Obj(lo, li) = &mut e.label {
                if *lo == o && *li > i {
                    *li -= 1;
                }
            }
            if let Some(ci) = &mut e.cinst {
                fix(ci);
            }
        }
        for e in &mut self.n.pents {
            if e.poly.0 == o && e.poly.1 > i {
                e.poly.1 -= 1;
            }
        }
        for c in &mut self.n.calls {
            fix(&mut c.callinst);
        }
    }

    /// `PortToPosition`: the position, in the caller's coordinates, of the pin of port
    /// `portno` of instance `inst`.
    fn port_to_position(&mut self, inst: InstRef, portno: i32) -> Option<Point> {
        let thisobj = self.inst_obj(inst)?;
        let ports = match self.symschem(thisobj) {
            Some(ss) if self.schemtype(thisobj) == SYMBOL => self.ports(ss),
            _ => self.ports(thisobj),
        };
        let port = ports.iter().find(|p| p.portid == portno)?;
        let lab = self.net_to_label(port.netid, thisobj)?;
        let pos = self.label_pos(lab);
        let (p, sc, rot) = self.placement(inst);
        let mut m = rxc_geom::Matrix::identity();
        m.pre_mult(p, sc, rot);
        Some(m.transform(pos))
    }

    /// `ratsnest`
    fn ratsnest(&mut self, thisinst: InstRef, style: u16, width: f32) {
        let Some(mut cschem) = self.inst_obj(thisinst) else {
            return;
        };
        let pschem = if self.schemtype(cschem) == SECONDARY {
            self.symschem(cschem).unwrap_or(cschem)
        } else {
            cschem
        };
        // Tag the wires of the netlist and forget the polygon list.
        let mut tagged: Vec<(ObjId, usize)> = Vec::new();
        for p in self.poly_list(pschem) {
            if let Some(e) = self.n.pents.get(p) {
                tagged.push(e.poly);
            }
        }
        self.onm(pschem).polygons = None;
        // Delete the tagged wires of the schematic and its secondary pages.
        for pg in 0..self.doc.pages.len() {
            let Some(pi) = self.page_inst(pg) else {
                continue;
            };
            let Some(po) = self.inst_obj(pi) else {
                continue;
            };
            let secondary = self.schemtype(po) == SECONDARY && self.symschem(po) == Some(pschem);
            if !secondary && pi != thisinst {
                continue;
            }
            let mut idxs: Vec<usize> = tagged.iter().filter(|t| t.0 == po).map(|t| t.1).collect();
            idxs.sort_unstable();
            idxs.dedup();
            for &i in idxs.iter().rev() {
                self.remove_part_fixup(po, i);
            }
        }
        // Connect the pins of each net point to point.
        for l in self.label_list(pschem) {
            let Some(ent) = self.lent(l).copied() else {
                continue;
            };
            let g = self.g(ent.g);
            let nets: Vec<i32> = if g.list.is_empty() {
                vec![g.id]
            } else {
                g.list.iter().map(|b| b.netid).collect()
            };
            for netid in nets {
                let mut points = 0;
                let mut newpoly: Option<(ObjId, usize)> = None;
                for c in self.call_ids(pschem) {
                    let Some(call) = self.call(c).cloned() else {
                        continue;
                    };
                    let Some(ccs) = call.cschem else { continue };
                    if ccs != cschem {
                        points = 0;
                    }
                    cschem = ccs;
                    for port in &call.ports {
                        if port.netid != netid {
                            continue;
                        }
                        match self.port_to_position(call.callinst, port.portid) {
                            Some(pos) => {
                                points += 1;
                                if points == 1 {
                                    let el = Element::new(
                                        RATSNESTCOLOR,
                                        Kind::Polygon(Polygon {
                                            style: (style & !UNCLOSED) | UNCLOSED,
                                            width,
                                            points: vec![pos],
                                        }),
                                    );
                                    let Some(ob) = self.doc.obj_mut(cschem) else {
                                        continue;
                                    };
                                    ob.parts.push(el.into());
                                    let idx = ob.parts.len() - 1;
                                    newpoly = Some((cschem, idx));
                                    self.addpoly(cschem, (cschem, idx), ent.g);
                                } else if let Some((po, pi)) = newpoly {
                                    if let Some(Kind::Polygon(pp)) = self
                                        .doc
                                        .obj_mut(po)
                                        .and_then(|x| x.parts.get_mut(pi))
                                        .map(|e| &mut e.kind)
                                    {
                                        if pp.points.len() < MAX_RATSNEST_POINTS {
                                            pp.points.push(pos);
                                        }
                                    }
                                }
                            }
                            None => {
                                self.msg("Error:  Cannot find pin connection in symbol!");
                            }
                        }
                    }
                }
            }
        }
    }

    /// `unnumber`
    fn unnumber(&mut self, cschem: ObjId, depth: usize) {
        if depth > DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if !self.traversed(call.callobj) {
                self.set_traversed(call.callobj, true);
                self.unnumber(call.callobj, depth + 1);
            }
            let found = ["index", "idx"].iter().find_map(|k| {
                self.doc
                    .obj(call.callobj)
                    .and_then(|o| o.param(k))
                    .map(|p| (k.to_string(), p.value.clone()))
            });
            if let Some((k, ParamValue::String(st))) = found {
                if textcomp(&st, b"?") {
                    if let Some(i) = self.inst_mut(call.callinst) {
                        if let Some(p) = i.params.iter().position(|x| x.key == k) {
                            i.params.remove(p);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_int_scan() {
        assert_eq!(scan_c_int("12)"), Some(12));
        assert_eq!(scan_c_int(" -3"), Some(-3));
        assert_eq!(scan_c_int("x"), None);
        assert_eq!(scan_c_int(""), None);
        assert_eq!(scan_c_int("99999999999"), Some(i32::MAX));
    }
}
