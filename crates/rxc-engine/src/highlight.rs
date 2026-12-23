// SPDX-License-Identifier: MIT
// Ported from xcircuit src/schema.c (startconnect, connectivity), src/netlist.c (highlightnetlist, highlightnet) and src/tclxcircuit.c (xctcl_netlist: highlight, unhighlight)
//! Net highlighting.
//!
//! The C program keeps a highlighted net per object (`object->highlight`) and draws the
//! one of the current object on every redraw, as long as the object's netlist is valid.
//! Here the engine keeps, per object, what `highlightnet` draws ([`Highlight`] records),
//! and [`Engine::highlights`] is the list for the current object, ready for a UI to draw
//! in the highlight color. Any change of the document drops all highlights (the C
//! program stops drawing them when the netlist becomes invalid and frees them when it
//! is rebuilt); a button release in the normal mode, `netlist unhighlight` and a new
//! highlight remove the current object's.

use crate::Engine;
use rxc_model::params::ExprEval;
use rxc_model::*;
use rxc_netlist::state::InstRef as NInst;
use rxc_netlist::{GList, NetDraw};
use std::collections::HashMap;

/// Parts of one object to draw in the highlight color (`highlightnet`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Highlight {
    /// The object whose parts are listed.
    pub object: ObjId,
    /// Wires and pin labels of `object` on the net, as part indices of `object`.
    pub parts: Vec<usize>,
    /// The instance elements leading from the current object down to `object`, as part
    /// indices (each one an instance in the object before it). Empty: `object` is the
    /// current object. Draw `parts` through these instances' transformations.
    pub path: Vec<usize>,
    /// Pin labels of `object` (a symbol or fundamental object connected to the net)
    /// where the C program draws a small "X" (`UDrawXDown`) instead of the label.
    pub marks: Vec<usize>,
}

impl Highlight {
    fn from_draw(d: NetDraw, prefix: &[usize]) -> Highlight {
        Highlight {
            object: d.object,
            parts: d.parts,
            path: prefix.iter().copied().chain(d.path).collect(),
            marks: d.marks,
        }
    }
}

/// The highlighted nets and the document they were computed for.
#[derive(Clone)]
pub(crate) struct HighlightState {
    /// Per object (`object->highlight`): what is drawn, with paths from that object.
    per_obj: HashMap<ObjId, Vec<Highlight>>,
    /// The document the drawings belong to.
    doc: Doc,
    /// The object [`Engine::highlights`] was made for.
    shown: Option<ObjId>,
}

impl Engine {
    /// Remove every highlighted net.
    pub fn clear_highlights(&mut self) {
        self.highlights.clear();
        self.hl = None;
    }

    /// Bring [`Engine::highlights`] up to date after a change of the document or of the
    /// current object. The engine calls this itself after its commands and tool events.
    pub fn sync_highlights(&mut self) {
        let Some(hl) = &self.hl else {
            if !self.highlights.is_empty() {
                self.highlights.clear();
            }
            return;
        };
        if crate::content_changed(&hl.doc, &self.doc) {
            self.clear_highlights();
            return;
        }
        let top = self.top_obj();
        if let Some(hl) = &mut self.hl {
            if hl.shown != top {
                hl.shown = top;
                self.highlights = top
                    .and_then(|t| hl.per_obj.get(&t))
                    .cloned()
                    .unwrap_or_default();
            }
        }
    }

    /// `highlightnetlist(topobject, topinstance, 0)`: remove the current object's
    /// highlighted net (`netlist unhighlight`).
    pub fn unhighlight(&mut self) {
        let top = self.top_obj();
        self.highlights.clear();
        if let (Some(hl), Some(t)) = (&mut self.hl, top) {
            hl.per_obj.remove(&t);
            hl.shown = Some(t);
            if hl.per_obj.is_empty() {
                self.hl = None;
            }
        }
    }

    /// Record a highlighted net: `per_obj` for `nettop`, `shown` drawn now.
    fn set_highlight(&mut self, nettop: ObjId, rel: Vec<Highlight>, shown: Vec<Highlight>) {
        let top = self.top_obj();
        let mut hl = self.hl.take().unwrap_or_else(|| HighlightState {
            per_obj: HashMap::new(),
            doc: Doc::new(),
            shown: None,
        });
        if rel.is_empty() {
            hl.per_obj.remove(&nettop);
        } else {
            hl.per_obj.insert(nettop, rel);
        }
        hl.doc = self.doc.clone();
        hl.shown = top;
        self.highlights = shown;
        self.hl = Some(hl);
    }

    /// The drawing of `net` highlighted in `nettop` (netlist instance `ninst`).
    fn net_drawing(
        &mut self,
        nettop: ObjId,
        ninst: NInst,
        net: &GList,
        ev: &mut dyn ExprEval,
    ) -> Vec<NetDraw> {
        let Some(top) = self.top_obj() else {
            return Vec::new();
        };
        self.with_netlister(ev, |n, doc, ev| {
            n.highlight(doc, ev, nettop, ninst, net, top)
        })
    }

    /// `netlist highlight <name>`: highlight the named net of the current object.
    pub(crate) fn highlight_named(&mut self, net: &GList, ev: &mut dyn ExprEval) {
        self.unhighlight();
        let (Some(top), Some(ti)) = (self.top_obj(), {
            let t = self.top;
            self.net_inst(t)
        }) else {
            return;
        };
        let d = self.net_drawing(top, ti, net, ev);
        let v: Vec<Highlight> = d
            .into_iter()
            .map(|d| Highlight::from_draw(d, &[]))
            .collect();
        self.set_highlight(top, v.clone(), v);
    }

    /// `startconnect`: highlight the net of the selection, if anything is selected
    /// (`netlist highlight` without arguments). Returns the net name.
    pub fn startconnect(&mut self, ev: &mut dyn ExprEval) -> Option<String> {
        if self.sel.is_empty() {
            return None;
        }
        self.connectivity(ev)
    }

    /// `connectivity`: highlight the net of the first selected wire or pin label, or of
    /// the wire or label under `save` (searched through the hierarchy), in the topmost
    /// object the net reaches. Prints the net name and returns it.
    // Ported from xcircuit src/schema.c (connectivity)
    pub fn connectivity(&mut self, ev: &mut dyn ExprEval) -> Option<String> {
        self.unhighlight();
        let top = self.top_obj()?;
        let t = self.top;
        let ti = self.net_inst(t)?;
        // The first selected element that looks like a network part.
        let mut ggen: Option<(ObjId, usize)> = None;
        let mut found = false;
        for &i in &self.sel {
            let Some(e) = self.doc.obj(top).and_then(|o| o.parts.get(i)) else {
                continue;
            };
            ggen = Some((top, i));
            match &e.kind {
                Kind::Label(l) if l.pin == LOCAL || l.pin == GLOBAL => {
                    found = true;
                    break;
                }
                Kind::Polygon(p) if !rxc_netlist::connect::nonnetwork(p.style) => {
                    found = true;
                    break;
                }
                _ => {}
            }
        }
        let mut push: Vec<usize> = Vec::new();
        if !found {
            let at = self.save;
            if let Some((chain, p)) =
                self.connect_select(top, None, POLYGON | LABEL | OBJINST, at, 0, ev)
            {
                if let Some((o, list)) = chain.last() {
                    if let Some(&i) = list.first() {
                        ggen = Some((*o, i));
                    }
                }
                push = p;
            }
        }
        let Some(elem) = ggen else {
            self.wprintf("No networks found near the cursor position");
            return None;
        };
        // The push list as netlist instances, from the current one down.
        let mut chain = vec![ti];
        let mut cur = top;
        for &i in &push {
            let Some(x) = self
                .doc
                .obj(cur)
                .and_then(|o| o.parts.get(i))
                .and_then(|e| e.as_instance())
            else {
                break;
            };
            chain.push(NInst::Part(cur, i));
            cur = x.thisobject;
        }
        let kind = self
            .doc
            .obj(elem.0)
            .and_then(|o| o.parts.get(elem.1))
            .map(|e| e.type_code());
        self.with_netlister(ev, |n, doc, ev| {
            if !n.is_valid(doc, ev, top) {
                n.destroy(doc, ev, top);
                n.create(doc, ev, ti, false);
            }
        });
        let resolved = match kind {
            Some(POLYGON) | Some(LABEL) => {
                let poly = kind == Some(POLYGON);
                self.with_netlister(ev, |n, doc, ev| {
                    n.resolve_element(doc, ev, &chain, elem, poly)
                })
            }
            _ => None,
        };
        let Some((net, level)) = resolved else {
            self.wprintf("Selected element is not part of a valid network.");
            return None;
        };
        let ninst = chain.get(level).copied().unwrap_or(ti);
        let nettop = match ninst {
            NInst::Page(_) => top,
            NInst::Part(o, i) => self
                .doc
                .obj(o)
                .and_then(|ob| ob.parts.get(i))
                .and_then(|e| e.as_instance())
                .map(|x| x.thisobject)
                .unwrap_or(top),
        };
        let draws = self.net_drawing(nettop, ninst, &net, ev);
        let prefix: Vec<usize> = push.iter().take(level).copied().collect();
        let rel: Vec<Highlight> = draws
            .iter()
            .cloned()
            .map(|d| Highlight::from_draw(d, &[]))
            .collect();
        let shown: Vec<Highlight> = draws
            .into_iter()
            .map(|d| Highlight::from_draw(d, &prefix))
            .collect();
        // The message names the net in the primary schematic.
        let pschem = match self.doc.obj(nettop) {
            Some(o) if o.schemtype == SECONDARY => o.symschem.unwrap_or(nettop),
            _ => nettop,
        };
        let names = self.with_netlister(ev, |n, doc, ev| {
            n.net_pin_names(doc, ev, &net, pschem, Some(ti))
        });
        let oname = self.doc.name(nettop).to_string();
        let msg = if net.list.is_empty() {
            let nm = names.first().cloned().unwrap_or_default();
            format!("Network is \"{nm}\" in {oname}")
        } else {
            let mut m = String::from("Network(s): ");
            for nm in &names {
                m.push_str(nm);
                m.push(' ');
            }
            m.push_str("in ");
            m.push_str(&oname);
            m
        };
        self.set_highlight(nettop, rel, shown);
        self.wprintf(msg);
        names.last().cloned()
    }
}
