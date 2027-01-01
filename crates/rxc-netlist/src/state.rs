// SPDX-License-Identifier: MIT
// Ported from xcircuit src/xcircuit.h (netlist structures), src/netlist.c (netmax, globalmax, NetToLabel, NetToPosition, getsubnet, translatedown, match_buses, copy_bus, d36a)
//! Netlist data structures and accessors.
//!
//! Ported from xcircuit src/xcircuit.h (Genericlist, Polylist, Labellist, Portlist,
//! Calllist, Netname) and src/netlist.c (netmax, globalmax, NetToLabel, NetToPosition,
//! getsubnet, porttonet, translatedown, match_buses, copy_bus).
//!
//! The C netlister links everything with pointers and casts `Labellist`/`Polylist`
//! entries to `Genericlist` to change their nets in place, often through aliases. Here
//! every net record lives in one arena ([`Netlister::gl`], indexed by [`G`]); label and
//! polygon list entries and temporary records refer to their record by index, so the
//! aliasing behaves exactly as in C. Linked lists keep their C order through explicit
//! `next` links (label/polygon lists) or head-first vectors (ports, calls).

use crate::index::Found;
use rxc_model::params::{has_params, resolve_string, ExprEval, ParamCtx};
use rxc_model::*;

/// Index of a net record (`Genericlist`) in the arena.
pub type G = usize;

/// One subnet of a bus (`buslist`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bus {
    pub netid: i32,
    pub subnetid: i32,
}

/// A net record (`Genericlist`): a single net (`list` empty, `id`) or a bus (`list`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GList {
    pub id: i32,
    pub list: Vec<Bus>,
}

/// Value standing in for `net.id` read from a bus record (a pointer in C, never equal
/// to a real net number).
pub const BUS_ID: i32 = i32::MIN;

impl GList {
    pub fn net(id: i32) -> GList {
        GList {
            id,
            list: Vec::new(),
        }
    }

    pub fn subnets(&self) -> usize {
        self.list.len()
    }

    /// `net.id` as the C union reads it.
    pub fn cid(&self) -> i32 {
        if self.list.is_empty() {
            self.id
        } else {
            BUS_ID
        }
    }

    /// Net ID of subnet `i` (or the single net).
    pub fn netid_at(&self, i: usize) -> i32 {
        if self.list.is_empty() {
            self.id
        } else {
            self.list.get(i).map(|b| b.netid).unwrap_or(0)
        }
    }

    /// The net IDs: the single net, or those of the bus.
    pub fn netids(&self) -> impl Iterator<Item = i32> + '_ {
        let single = self.list.is_empty().then_some(self.id);
        single.into_iter().chain(self.list.iter().map(|b| b.netid))
    }

    /// The highest net ID, at least 0.
    pub fn max(&self) -> i32 {
        self.netids().fold(0, i32::max)
    }
}

/// An instance (`objinstptr`): a page's top instance or an instance element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstRef {
    Page(usize),
    Part(ObjId, usize),
}

/// A label (`labelptr`): an element of an object, or a global-net label (not in any
/// object, `new_global_pin`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabRef {
    Obj(ObjId, usize),
    Global(usize),
}

/// Labellist entry.
#[derive(Clone, Copy, Debug)]
pub struct LEntry {
    pub g: G,
    pub cschem: ObjId,
    pub cinst: Option<InstRef>,
    pub label: LabRef,
    pub next: Option<usize>,
}

/// Polylist entry.
#[derive(Clone, Copy, Debug)]
pub struct PEntry {
    pub g: G,
    pub cschem: ObjId,
    pub poly: (ObjId, usize),
    pub next: Option<usize>,
}

/// Portlist entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    pub portid: i32,
    pub netid: i32,
}

/// Calllist entry.
#[derive(Clone, Debug)]
pub struct Call {
    pub cschem: Option<ObjId>,
    pub callinst: InstRef,
    pub callobj: ObjId,
    pub devname: Option<Vec<u8>>,
    pub devindex: i32,
    /// Head first.
    pub ports: Vec<Port>,
}

/// Netname entry (local pin names for flattening).
#[derive(Clone, Debug)]
pub struct Netname {
    pub netid: i32,
    pub localpin: Vec<StringPart>,
}

/// The netlist fields of an object (`labels`, `polygons`, `ports`, `calls`, `netnames`).
#[derive(Clone, Debug, Default)]
pub struct ObjNet {
    pub labels: Option<usize>,
    pub polygons: Option<usize>,
    /// Head first.
    pub ports: Vec<Port>,
    /// Call ids, head first.
    pub calls: Vec<usize>,
    /// Head first.
    pub netnames: Vec<Netname>,
    /// `valid`: the netlist of this object is up to date. Kept here, not in the
    /// document, so that a new netlister never trusts a netlist it does not hold.
    pub valid: bool,
    /// `traversed`
    pub traversed: bool,
}

/// A global-net label (`new_global_pin`): pin type GLOBAL at (0, 0).
#[derive(Clone, Debug)]
pub struct GlobalLabel {
    pub string: Vec<StringPart>,
}

/// Netlister state that the C program keeps in objects and globals. It persists between
/// netlist commands, as in XCircuit (a valid netlist is reused; device numbering and
/// temporary pins carry over).
#[derive(Debug)]
pub struct Netlister {
    pub gl: Vec<GList>,
    pub lents: Vec<LEntry>,
    pub pents: Vec<PEntry>,
    pub calls: Vec<Call>,
    pub nets: Vec<ObjNet>,
    pub global_labels: Option<usize>,
    pub globals: Vec<GlobalLabel>,
    /// `break_up_bus`'s static result record.
    pub bus_static: G,
    /// `flatrecord`, head first: (device name, index).
    pub flatrecord: Vec<(Vec<u8>, u32)>,
    /// Include-once files (identity keys).
    pub included: Vec<u64>,
    pub spice_end: bool,
}

impl Default for Netlister {
    fn default() -> Self {
        Netlister::new()
    }
}

impl Netlister {
    pub fn new() -> Netlister {
        Netlister {
            gl: vec![GList::default()],
            lents: Vec::new(),
            pents: Vec::new(),
            calls: Vec::new(),
            nets: Vec::new(),
            global_labels: None,
            globals: Vec::new(),
            bus_static: 0,
            flatrecord: Vec::new(),
            included: Vec::new(),
            spice_end: true,
        }
    }
}

/// Working context: the document, the expression evaluator and the netlister state.
pub struct Cx<'a> {
    pub doc: &'a mut Doc,
    pub ev: &'a mut dyn ExprEval,
    pub n: &'a mut Netlister,
    pub(crate) found: Found,
}

pub const MATCH_EXACT: i32 = 0;
pub const MATCH_SUBNETS: i32 = 1;
pub const MATCH_SIZE: i32 = 2;

/// `ONDIST`
pub const ONDIST: i64 = 4;

/// `onsegment`
pub fn onsegment(a: Point, b: Point, x: Point) -> bool {
    rxc_geom::find_dist(a, b, x) <= ONDIST
}

/// `proximity`
pub fn proximity(p1: Point, p2: Point) -> bool {
    let dx = p1.x as i32 - p2.x as i32;
    let dy = p1.y as i32 - p2.y as i32;
    (dx.abs() as i64) < ONDIST && (dy.abs() as i64) < ONDIST
}

/// `EndPoint(n)` as a count (negative becomes 0).
pub fn end_point(n: usize) -> usize {
    if n == 1 {
        1
    } else {
        n.saturating_sub(1)
    }
}

/// `NextPoint(n)`
pub fn next_point(n: usize) -> usize {
    if n == 1 {
        0
    } else {
        1
    }
}

/// `d36a`: base-36 string of a positive number ("" for zero or negative).
pub fn d36a(number: i64) -> String {
    let mut out = Vec::new();
    let mut locn = number;
    let mut i = 0;
    while locn > 0 && i < 9 {
        let rem = (locn % 36) as u8;
        locn /= 36;
        out.push(if rem < 10 {
            rem + b'0'
        } else {
            rem - 10 + b'A'
        });
        i += 1;
    }
    out.reverse();
    String::from_utf8_lossy(&out).into_owned()
}

/// Is the first part of a label string a font (a non-temporary label)?
pub fn font_first(s: &[StringPart]) -> bool {
    matches!(s.first(), Some(StringPart::Font(_)))
}

impl Cx<'_> {
    // ----- net records ---------------------------------------------------------------

    pub fn newg(&mut self, g: GList) -> G {
        self.n.gl.push(g);
        self.n.gl.len() - 1
    }

    pub fn g(&self, g: G) -> GList {
        self.n.gl.get(g).cloned().unwrap_or_default()
    }

    pub fn gref(&self, g: G) -> Option<&GList> {
        self.n.gl.get(g)
    }

    pub fn gm(&mut self, g: G) -> Option<&mut GList> {
        self.found.nets_changed();
        self.n.gl.get_mut(g)
    }

    pub fn subnets(&self, g: G) -> usize {
        self.gref(g).map(|x| x.subnets()).unwrap_or(0)
    }

    /// `copy_bus(dest, source)`
    pub fn copy_bus(&mut self, dest: G, source: G) {
        let s = self.g(source);
        if let Some(d) = self.gm(dest) {
            *d = s;
        }
    }

    /// Set `net.id` of a record (a single net).
    pub fn set_id(&mut self, g: G, id: i32) {
        if let Some(d) = self.gm(g) {
            d.list.clear();
            d.id = id;
        }
    }

    // ----- objects -------------------------------------------------------------------

    pub fn schemtype(&self, o: ObjId) -> u8 {
        self.doc.obj(o).map(|x| x.schemtype).unwrap_or(NONETWORK)
    }

    pub fn symschem(&self, o: ObjId) -> Option<ObjId> {
        self.doc.obj(o).and_then(|x| x.symschem)
    }

    /// The master schematic holding the netlist (`SECONDARY` -> its `symschem`).
    pub fn pschem(&self, o: ObjId) -> ObjId {
        if self.schemtype(o) == SECONDARY {
            self.symschem(o).unwrap_or(o)
        } else {
            o
        }
    }

    pub fn name(&self, o: ObjId) -> String {
        self.doc.name(o).to_string()
    }

    pub fn nparts(&self, o: ObjId) -> usize {
        self.doc.obj(o).map(|x| x.parts.len()).unwrap_or(0)
    }

    pub fn part(&self, o: ObjId, i: usize) -> Option<&Element> {
        self.doc.obj(o).and_then(|x| x.parts.get(i)).map(|e| &**e)
    }

    pub fn on(&self, o: ObjId) -> Option<&ObjNet> {
        self.n.nets.get(o.0)
    }

    pub fn onm(&mut self, o: ObjId) -> &mut ObjNet {
        if self.n.nets.len() <= o.0 {
            self.n.nets.resize_with(o.0 + 1, ObjNet::default);
        }
        // The resize above guarantees the index exists.
        let len = self.n.nets.len();
        let idx = o.0.min(len.saturating_sub(1));
        &mut self.n.nets[idx]
    }

    pub fn labels_head(&self, o: ObjId) -> Option<usize> {
        self.on(o).and_then(|x| x.labels)
    }

    pub fn polys_head(&self, o: ObjId) -> Option<usize> {
        self.on(o).and_then(|x| x.polygons)
    }

    /// Label list entries of an object, in list order.
    pub fn label_list(&self, o: ObjId) -> Vec<usize> {
        self.walk_labels(self.labels_head(o))
    }

    pub fn walk_labels(&self, start: Option<usize>) -> Vec<usize> {
        self.labels_from(start).collect()
    }

    /// The label list from entry `cur` on (as many entries as there are at most, should
    /// it be a cycle).
    pub(crate) fn labels_from(&self, mut cur: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        let lents = &self.n.lents;
        let next = move || {
            let i = cur?;
            cur = lents.get(i).and_then(|e| e.next);
            Some(i)
        };
        std::iter::from_fn(next).take(lents.len() + 1)
    }

    pub(crate) fn labels(&self, o: ObjId) -> impl Iterator<Item = usize> + '_ {
        self.labels_from(self.labels_head(o))
    }

    pub(crate) fn polys(&self, o: ObjId) -> impl Iterator<Item = usize> + '_ {
        let pents = &self.n.pents;
        let mut cur = self.polys_head(o);
        let next = move || {
            let i = cur?;
            cur = pents.get(i).and_then(|e| e.next);
            Some(i)
        };
        std::iter::from_fn(next).take(pents.len() + 1)
    }

    pub fn poly_list(&self, o: ObjId) -> Vec<usize> {
        self.polys(o).collect()
    }

    pub fn lent(&self, l: usize) -> Option<&LEntry> {
        self.n.lents.get(l)
    }

    pub fn lnext(&self, l: usize) -> Option<usize> {
        self.n.lents.get(l).and_then(|e| e.next)
    }

    pub fn lg(&self, l: usize) -> G {
        self.n.lents.get(l).map(|e| e.g).unwrap_or(0)
    }

    pub fn pg(&self, p: usize) -> G {
        self.n.pents.get(p).map(|e| e.g).unwrap_or(0)
    }

    pub fn ports(&self, o: ObjId) -> Vec<Port> {
        self.on(o).map(|x| x.ports.clone()).unwrap_or_default()
    }

    pub fn call_ids(&self, o: ObjId) -> Vec<usize> {
        self.on(o).map(|x| x.calls.clone()).unwrap_or_default()
    }

    pub fn call(&self, c: usize) -> Option<&Call> {
        self.n.calls.get(c)
    }

    pub fn callm(&mut self, c: usize) -> Option<&mut Call> {
        self.found.numbers = None;
        self.n.calls.get_mut(c)
    }

    pub fn has_calls(&self, o: ObjId) -> bool {
        self.on(o).is_some_and(|x| !x.calls.is_empty())
    }

    pub fn traversed(&self, o: ObjId) -> bool {
        self.on(o).is_some_and(|x| x.traversed)
    }

    pub fn set_traversed(&mut self, o: ObjId, v: bool) {
        if self.doc.obj(o).is_some() {
            self.onm(o).traversed = v;
        }
    }

    pub fn valid(&self, o: ObjId) -> bool {
        self.on(o).is_some_and(|x| x.valid)
    }

    // ----- instances -----------------------------------------------------------------

    pub fn inst(&self, r: InstRef) -> Option<&Instance> {
        match r {
            InstRef::Page(n) => self.doc.pages.get(n).and_then(|p| p.pageinst.as_ref()),
            InstRef::Part(o, i) => self.part(o, i).and_then(|e| e.as_instance()),
        }
    }

    pub fn inst_mut(&mut self, r: InstRef) -> Option<&mut Instance> {
        match r {
            InstRef::Page(n) => self.doc.pages.get_mut(n).and_then(|p| p.pageinst.as_mut()),
            InstRef::Part(o, i) => {
                match self
                    .doc
                    .obj_mut(o)
                    .and_then(|x| x.parts.get_mut(i))
                    .map(|e| &mut e.kind)
                {
                    Some(Kind::Instance(inst)) => Some(inst),
                    _ => None,
                }
            }
        }
    }

    pub fn inst_obj(&self, r: InstRef) -> Option<ObjId> {
        self.inst(r).map(|i| i.thisobject)
    }

    pub fn page_inst(&self, n: usize) -> Option<InstRef> {
        self.doc
            .pages
            .get(n)
            .and_then(|p| p.pageinst.as_ref())
            .map(|_| InstRef::Page(n))
    }

    /// The current page's instance (`areawin->topinstance`).
    pub fn topinstance(&self) -> Option<InstRef> {
        self.page_inst(self.doc.page)
    }

    /// Placement of an instance (position, scale, rotation).
    pub fn placement(&self, r: InstRef) -> (Point, f32, f32) {
        self.inst(r)
            .map(|i| (i.position, i.scale, i.rotation))
            .unwrap_or((Point::new(0, 0), 1.0, 0.0))
    }

    /// `calcinstbbox` on an instance element: (llx, lly, urx, ury).
    pub fn calcinstbbox(&self, r: InstRef) -> (i16, i16, i16, i16) {
        let mut e = rxc_geom::Extents::empty();
        if let Some(i) = self.inst(r) {
            e.add_all(&rxc_text::bbox::objinstbbox(i, 0));
        }
        (e.llx, e.lly, e.urx, e.ury)
    }

    // ----- labels and polygons -------------------------------------------------------

    pub fn label_pos(&self, l: LabRef) -> Point {
        match l {
            LabRef::Obj(o, i) => self
                .part(o, i)
                .and_then(|e| e.as_label())
                .map(|x| x.position)
                .unwrap_or_default(),
            LabRef::Global(_) => Point::new(0, 0),
        }
    }

    pub fn label_pin(&self, l: LabRef) -> u8 {
        match l {
            LabRef::Obj(o, i) => self
                .part(o, i)
                .and_then(|e| e.as_label())
                .map(|x| x.pin)
                .unwrap_or(0),
            LabRef::Global(_) => GLOBAL,
        }
    }

    pub fn label_str(&self, l: LabRef) -> &[StringPart] {
        match l {
            LabRef::Obj(o, i) => self
                .part(o, i)
                .and_then(|e| e.as_label())
                .map(|x| x.string.as_slice())
                .unwrap_or(&[]),
            LabRef::Global(g) => self
                .n
                .globals
                .get(g)
                .map(|x| x.string.as_slice())
                .unwrap_or(&[]),
        }
    }

    pub fn label_str_mut(&mut self, l: LabRef) -> Option<&mut Vec<StringPart>> {
        match l {
            LabRef::Obj(o, i) => match self
                .doc
                .obj_mut(o)
                .and_then(|x| x.parts.get_mut(i))
                .map(|e| &mut e.kind)
            {
                Some(Kind::Label(lab)) => Some(&mut lab.string),
                _ => None,
            },
            LabRef::Global(g) => self.n.globals.get_mut(g).map(|x| &mut x.string),
        }
    }

    /// First part's text of a temporary label (`label->string->data.string`).
    pub fn temp_text(&self, l: LabRef) -> Option<Vec<u8>> {
        match self.label_str(l).first() {
            Some(StringPart::Text(t)) => Some(t.clone()),
            _ => None,
        }
    }

    pub fn set_temp_text(&mut self, l: LabRef, t: Vec<u8>) {
        if let Some(s) = self.label_str_mut(l) {
            if let Some(StringPart::Text(x)) = s.first_mut() {
                *x = t;
            }
        }
    }

    pub fn label_font_first(&self, l: LabRef) -> bool {
        font_first(self.label_str(l))
    }

    pub(crate) fn points(&self, p: (ObjId, usize)) -> &[Point] {
        self.part(p.0, p.1)
            .and_then(|e| e.as_polygon())
            .map_or(&[], |x| &x.points)
    }

    pub fn poly_points(&self, p: (ObjId, usize)) -> Vec<Point> {
        self.points(p).to_vec()
    }

    // ----- strings with parameters ---------------------------------------------------

    /// Resolve a label string with parameters from `inst`, or from the current page
    /// object when there is no instance (`linkstring` with a NULL instance).
    pub fn resolve(&mut self, parts: &[StringPart], inst: Option<InstRef>) -> Vec<StringPart> {
        let doc: &Doc = self.doc;
        let instref = inst.and_then(|r| match r {
            InstRef::Page(n) => doc.pages.get(n).and_then(|p| p.pageinst.as_ref()),
            InstRef::Part(o, i) => doc
                .obj(o)
                .and_then(|x| x.parts.get(i))
                .and_then(|e| e.as_instance()),
        });
        match instref {
            Some(i) => {
                let op = doc
                    .obj(i.thisobject)
                    .map(|o| o.params.as_slice())
                    .unwrap_or(&[]);
                let ctx = ParamCtx {
                    objparams: op,
                    inst: Some(i),
                };
                resolve_string(parts, &ctx, false, self.ev)
            }
            None => {
                let op = doc
                    .pages
                    .get(doc.page)
                    .and_then(|p| p.object())
                    .and_then(|o| doc.obj(o))
                    .map(|o| o.params.as_slice())
                    .unwrap_or(&[]);
                let ctx = ParamCtx {
                    objparams: op,
                    inst: None,
                };
                resolve_string(parts, &ctx, false, self.ev)
            }
        }
    }

    /// Resolve a label's string.
    pub fn resolve_label(&mut self, l: LabRef, inst: Option<InstRef>) -> Vec<StringPart> {
        let s = self.label_str(l).to_vec();
        self.resolve(&s, inst)
    }

    /// Is the string of `l`, resolved for `inst`, the same as `other`
    /// (`stringcomprelaxed`)?
    pub(crate) fn label_is(
        &mut self,
        l: LabRef,
        inst: Option<InstRef>,
        other: &[StringPart],
    ) -> bool {
        let s = self.label_str(l);
        if !has_params(s) {
            return self.stringcomprelaxed(s, other) == 0;
        }
        let r = self.resolve_label(l, inst);
        self.stringcomprelaxed(&r, other) == 0
    }

    /// `textprint`
    pub fn textprint(&mut self, parts: &[StringPart], inst: Option<InstRef>) -> Vec<u8> {
        let r = self.resolve(parts, inst);
        rxc_model::params::textprint_resolved(&r)
    }

    pub fn is_symbol_font(&self, f: i32) -> bool {
        usize::try_from(f)
            .ok()
            .and_then(|i| self.doc.fonts.get(i))
            .is_some_and(|x| x.family == "Symbol")
    }

    pub fn is_isolatin1(&self, f: i32) -> bool {
        usize::try_from(f)
            .ok()
            .and_then(|i| self.doc.fonts.get(i))
            .is_some_and(|x| (x.flags & 0xf80) == 0x100)
    }

    pub fn msg(&mut self, s: impl Into<String>) {
        self.doc.msg(s);
    }

    // ----- net queries ---------------------------------------------------------------

    /// `netmax`
    pub fn netmax(&self, o: ObjId) -> i32 {
        *self.found.netmax.borrow_mut().entry(o).or_insert_with(|| {
            let polys = self.polys(o).map(|p| self.pg(p));
            let labels = self.labels(o).map(|l| self.lg(l));
            polys
                .chain(labels)
                .filter_map(|g| self.gref(g))
                .fold(0, |m, g| m.max(g.max()))
        })
    }

    /// `globalmax`
    pub fn globalmax(&self) -> i32 {
        self.labels_from(self.n.global_labels)
            .filter_map(|l| self.gref(self.lg(l)))
            .flat_map(|g| g.netids())
            .fold(0, i32::min)
    }

    fn net_labels(&self, netid: i32, o: ObjId) -> impl Iterator<Item = usize> + '_ {
        self.labels_from(if netid < 0 {
            self.n.global_labels
        } else {
            self.labels_head(o)
        })
    }

    /// `NetToLabel`
    pub fn net_to_label(&self, netid: i32, o: ObjId) -> Option<LabRef> {
        if let Some(found) = self.names(netid, o, |n| n.labels.get(&netid).copied()) {
            return found;
        }
        let mut standby = None;
        for l in self.net_labels(netid, o) {
            let Some(e) = self.lent(l) else { continue };
            let Some(g) = self.gref(e.g) else { continue };
            if g.netids().any(|n| n == netid) {
                if self.label_font_first(e.label) {
                    return Some(e.label);
                }
                standby = standby.or(Some(e.label));
            }
        }
        standby
    }

    /// `NetToPosition`
    pub fn net_to_position(&self, netid: i32, o: ObjId) -> Option<Point> {
        let has = |g: G| self.gref(g).is_some_and(|g| g.netids().any(|n| n == netid));
        if let Some(e) = self
            .polys(o)
            .filter_map(|p| self.n.pents.get(p))
            .find(|e| has(e.g))
        {
            return self.points(e.poly).first().copied();
        }
        self.net_labels(netid, o)
            .filter_map(|l| self.lent(l))
            .find(|e| has(e.g))
            .map(|e| self.label_pos(e.label))
    }

    /// `getsubnet`
    pub fn getsubnet(&self, netid: i32, o: ObjId) -> i32 {
        if let Some(found) = self.names(netid, o, |n| n.subnets.get(&netid).copied()) {
            return found.unwrap_or(-1);
        }
        let polys = self.polys(o).map(|p| self.pg(p));
        let labels = self.net_labels(netid, o).map(|l| self.lg(l));
        for g in polys.chain(labels).filter_map(|g| self.gref(g)) {
            if g.list.is_empty() {
                if g.id == netid {
                    return -1;
                }
            } else if let Some(b) = g.list.iter().find(|b| b.netid == netid) {
                return b.subnetid;
            }
        }
        -1
    }

    /// `translatedown`
    pub fn translatedown(&self, portid: i32, nextobj: ObjId) -> i32 {
        self.ports(nextobj)
            .iter()
            .find(|p| p.portid == portid)
            .map(|p| p.netid)
            .unwrap_or(0)
    }

    /// `match_buses`
    pub fn match_buses(&self, a: G, b: G, mode: i32) -> bool {
        let none = GList::default();
        let l1 = self.gref(a).unwrap_or(&none);
        let l2 = self.gref(b).unwrap_or(&none);
        let (s1, s2) = (l1.subnets(), l2.subnets());
        // A wire (no subnets) matches a bus of one subnet; other sizes never match.
        if s1 != s2 && ((s1 != 0 && s2 != 0) || (s1 != 1 && s2 != 1)) {
            return false;
        }
        if mode == MATCH_SIZE {
            return true;
        }
        if s1 == 0 {
            if mode == MATCH_SUBNETS {
                return true;
            }
            if s2 != 0 {
                if l1.id != l2.netid_at(0) {
                    return false;
                }
            } else if l1.id != l2.id {
                return false;
            }
        } else if s2 == 0 {
            if mode == MATCH_SUBNETS {
                return true;
            }
            if l1.netid_at(0) != l2.id {
                return false;
            }
        } else {
            for i in 0..s1 {
                let b1 = l1.list.get(i).copied().unwrap_or_default();
                let b2 = l2.list.get(i).copied().unwrap_or_default();
                if b1.subnetid != -1 && b1.subnetid != b2.subnetid {
                    return false;
                }
            }
            if mode == MATCH_SUBNETS {
                return true;
            }
            for i in 0..s1 {
                let b1 = l1.list.get(i).copied().unwrap_or_default();
                let b2 = l2.list.get(i).copied().unwrap_or_default();
                if b1.netid != b2.netid {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base36() {
        assert_eq!(d36a(0), "");
        assert_eq!(d36a(1), "1");
        assert_eq!(d36a(10), "A");
        assert_eq!(d36a(36), "10");
        assert_eq!(d36a(-3), "");
    }

    #[test]
    fn points() {
        assert_eq!(end_point(1), 1);
        assert_eq!(end_point(0), 0);
        assert_eq!(end_point(4), 3);
        assert!(proximity(Point::new(0, 0), Point::new(3, -3)));
        assert!(!proximity(Point::new(0, 0), Point::new(4, 0)));
        assert!(onsegment(
            Point::new(0, 0),
            Point::new(10, 0),
            Point::new(5, 2)
        ));
    }
}
