// SPDX-License-Identifier: MIT
// Ported from xcircuit src/netlist.c (highlightnet, highlightnetlist, is_resolved, translateup) and src/schema.c (connectivity)
//! Net highlighting: which parts the C program draws in the highlight color for a net
//! (`highlightnet`), and the net of a picked element translated up the hierarchy to the
//! topmost object it reaches (`is_resolved`, `translateup`).

use crate::connect::DEPTH_LIMIT;
use crate::state::*;
use crate::strings::textprintsubnet;
use rxc_model::params::ExprEval;
use rxc_model::*;

/// The share of one object in a highlighted net, as `highlightnet` draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetDraw {
    /// Instance part indices leading from the object the net was highlighted in down
    /// to `object` (empty: that object itself).
    pub path: Vec<usize>,
    pub object: ObjId,
    /// Wires and pin labels of `object` on the net.
    pub parts: Vec<usize>,
    /// Pin labels of `object` (a symbol or fundamental object instanced on the net)
    /// marked with an "X" at their position (`UDrawXDown`).
    pub marks: Vec<usize>,
}

impl Netlister {
    /// `highlightnetlist(nettop, inst, 1)`: what is drawn for `net` highlighted in
    /// `nettop` (instance `inst`); labels are drawn only if `nettop` is `topobject`.
    // Ported from xcircuit src/netlist.c (highlightnetlist, highlightnet)
    pub fn highlight(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        nettop: ObjId,
        inst: InstRef,
        net: &GList,
        topobject: ObjId,
    ) -> Vec<NetDraw> {
        let cx = Cx { doc, ev, n: self };
        let mut out: Vec<NetDraw> = Vec::new();
        let mut path = Vec::new();
        for lbus in 0..net.subnets().max(1) {
            let netid = net.netid_at(lbus);
            cx.highlightnet(nettop, Some(inst), netid, topobject, &mut path, &mut out, 0);
        }
        out.retain(|d| !d.parts.is_empty() || !d.marks.is_empty());
        out
    }

    /// `is_resolved`: the net of element `elem` (a wire if `poly`, else a label) of the
    /// object at the end of `chain` (instances from the current one down), translated
    /// up the chain as far as it reaches. Returns the net and the index in `chain` of
    /// the topmost object containing it.
    // Ported from xcircuit src/netlist.c (is_resolved)
    pub fn resolve_element(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        chain: &[InstRef],
        elem: (ObjId, usize),
        poly: bool,
    ) -> Option<(GList, usize)> {
        let cx = Cx { doc, ev, n: self };
        cx.is_resolved(chain, 0, elem, poly)
    }

    /// The names `connectivity` prints for a net: `nettopin(id, master, NULL)` printed
    /// with the parameters of `inst`, one per subnet of a bus.
    // Ported from xcircuit src/schema.c (connectivity)
    pub fn net_pin_names(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        net: &GList,
        master: ObjId,
        inst: Option<InstRef>,
    ) -> Vec<String> {
        let mut cx = Cx { doc, ev, n: self };
        let buschar = cx.doc.buschar;
        let mut names = Vec::new();
        if net.list.is_empty() {
            let ppin = cx.nettopin(net.id, master, None).unwrap_or_default();
            names.push(cx.textprint(&ppin, inst));
        } else {
            for b in &net.list {
                let ppin = cx.nettopin(b.netid, master, None).unwrap_or_default();
                let t = cx.textprint(&ppin, inst);
                names.push(textprintsubnet(t, b.subnetid, buschar));
            }
        }
        names
            .into_iter()
            .map(|v| String::from_utf8_lossy(&v).into_owned())
            .collect()
    }
}

impl Cx<'_> {
    #[allow(clippy::too_many_arguments)]
    fn highlightnet(
        &self,
        cschem: ObjId,
        cinst: Option<InstRef>,
        netid: i32,
        topobject: ObjId,
        path: &mut Vec<usize>,
        out: &mut Vec<NetDraw>,
        depth: usize,
    ) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let pschem = self.pschem(cschem);
        for p in self.poly_list(pschem) {
            let Some(e) = self.n.pents.get(p) else {
                continue;
            };
            if e.cschem != cschem {
                continue;
            }
            let Some(g) = self.gref(e.g) else { continue };
            if (0..g.subnets().max(1)).any(|b| g.netid_at(b) == netid) {
                add(out, path, e.poly.0, e.poly.1, false);
            }
        }
        // Labels are drawn only in the top-level object.
        if cschem == topobject {
            let list = self.label_list(pschem);
            let mut k = 0;
            while let Some(&l) = list.get(k) {
                k += 1;
                let Some(e) = self.lent(l) else { continue };
                if e.cschem != cschem || (e.cinst.is_some() && e.cinst != cinst) {
                    continue;
                }
                if let Some(g) = self.gref(e.g) {
                    if (0..g.subnets().max(1)).any(|b| g.netid_at(b) == netid)
                        && self.label_font_first(e.label)
                    {
                        if let LabRef::Obj(o, i) = e.label {
                            add(out, path, o, i, false);
                        }
                    }
                }
                // A unique instance: skip the other instances of this label.
                if e.cinst.is_some() {
                    while let Some(n) = list.get(k).and_then(|&x| self.lent(x)) {
                        if n.label != e.label {
                            break;
                        }
                        k += 1;
                    }
                }
            }
        }
        for c in self.call_ids(pschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if call.cschem != Some(cschem) {
                continue;
            }
            let InstRef::Part(_, idx) = call.callinst else {
                continue;
            };
            for port in call.ports.iter().filter(|p| p.netid == netid) {
                let Some(iobj) = self.inst_obj(call.callinst) else {
                    continue;
                };
                path.push(idx);
                let st = self.schemtype(iobj);
                if self.symschem(iobj).is_none() && st != FUNDAMENTAL && st != TRIVIAL {
                    let netto = self.translatedown(port.portid, call.callobj);
                    self.highlightnet(
                        call.callobj,
                        Some(call.callinst),
                        netto,
                        topobject,
                        path,
                        out,
                        depth + 1,
                    );
                } else if let Some(LabRef::Obj(o, i)) =
                    self.port_to_label(call.callinst, port.portid)
                {
                    add(out, path, o, i, true);
                }
                path.pop();
            }
        }
    }

    fn is_resolved(
        &self,
        chain: &[InstRef],
        level: usize,
        elem: (ObjId, usize),
        poly: bool,
    ) -> Option<(GList, usize)> {
        if level > DEPTH_LIMIT {
            return None;
        }
        let thisobj = self.inst_obj(*chain.get(level)?)?;
        let pschem = self.pschem(thisobj);
        if let Some(&next) = chain.get(level + 1) {
            let r = self.is_resolved(chain, level + 1, elem, poly)?;
            let nextobj = self.inst_obj(next)?;
            return match self.translateup(&r.0, pschem, nextobj, next) {
                None => Some(r),
                Some(g) => Some((g, level)),
            };
        }
        let g = if poly {
            self.poly_list(pschem)
                .into_iter()
                .filter_map(|p| self.n.pents.get(p))
                .find(|e| e.poly == elem)
                .map(|e| e.g)
        } else {
            self.label_list(pschem)
                .into_iter()
                .filter_map(|l| self.lent(l))
                .find(|e| e.label == LabRef::Obj(elem.0, elem.1))
                .map(|e| e.g)
        }?;
        Some((self.gref(g)?.clone(), level))
    }

    // Ported from xcircuit src/netlist.c (translateup)
    fn translateup(
        &self,
        rlist: &GList,
        thisobj: ObjId,
        nextobj: ObjId,
        nextinst: InstRef,
    ) -> Option<GList> {
        let mut tmp = rlist.clone();
        // As in C, the port number carries over from the previous subnet when no port
        // of `nextobj` is on the net.
        let mut portid = 0;
        for lbus in 0..rlist.subnets().max(1) {
            let rnet = rlist.netid_at(lbus);
            if let Some(p) = self.ports(nextobj).iter().find(|p| p.netid == rnet) {
                portid = p.portid;
            }
            let mut upnet = 0;
            for c in self.call_ids(thisobj) {
                let Some(call) = self.call(c) else { continue };
                if call.callinst == nextinst {
                    if let Some(p) = call.ports.iter().find(|p| p.portid == portid) {
                        upnet = p.netid;
                        break;
                    }
                }
            }
            if upnet == 0 {
                return None;
            }
            if tmp.list.is_empty() {
                tmp.id = upnet;
            } else if let Some(b) = tmp.list.get_mut(lbus) {
                b.netid = upnet;
                b.subnetid = self.getsubnet(upnet, thisobj);
            }
        }
        Some(tmp)
    }
}

/// Add part `idx` of `obj` (below `path`) to the drawing, as a mark or a part.
fn add(out: &mut Vec<NetDraw>, path: &[usize], obj: ObjId, idx: usize, mark: bool) {
    let pos = match out.iter().position(|d| d.object == obj && d.path == path) {
        Some(p) => p,
        None => {
            out.push(NetDraw {
                path: path.to_vec(),
                object: obj,
                parts: Vec::new(),
                marks: Vec::new(),
            });
            out.len() - 1
        }
    };
    if let Some(d) = out.get_mut(pos) {
        let v = if mark { &mut d.marks } else { &mut d.parts };
        if !v.contains(&idx) {
            v.push(idx);
        }
    }
}
