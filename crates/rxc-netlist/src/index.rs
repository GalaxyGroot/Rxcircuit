// SPDX-License-Identifier: MIT
//! Where the net elements of an object are, while its nets are being made.
//!
//! The C program walks an object's whole label and polygon lists for every pin and every
//! wire. Here the elements are also kept by position, so that only those near a point or
//! a wire are looked at, in list order. The index lives as long as one netlist command
//! makes nets, when elements are added but none is moved; without it every element of
//! the list is returned.

use crate::connect::pt;
use crate::state::*;
use rxc_model::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Size of an index cell, in drawing units.
const CELL: i32 = 512;
/// How far from a segment a point can be and still pass [`onsegment`]: 2 units, and the
/// rounding of its single-precision arithmetic on the longest segments.
const REACH: i32 = 64;
/// Most cells to look up or to enter a segment in; larger ones are handled as a list.
const MAX_CELLS: i32 = 64;

/// A box: llx, lly, urx, ury.
type Area = [i32; 4];

/// What a netlist command has found out and can use again.
#[derive(Default)]
pub struct Found {
    /// Positions by object; only while nets are made.
    places: Option<HashMap<ObjId, Places>>,
    /// Highest net number by object.
    pub(crate) netmax: RefCell<HashMap<ObjId, i32>>,
    /// The nets by object; only while a netlist is written.
    pub(crate) names: Option<RefCell<HashMap<ObjId, Names>>>,
    /// The device numbers in use, for the object and device name asked for last.
    pub(crate) numbers: Option<Numbers>,
}

impl Found {
    /// A net record may have changed.
    pub(crate) fn nets_changed(&mut self) {
        self.netmax.get_mut().clear();
        if let Some(n) = &mut self.names {
            n.get_mut().clear();
        }
    }
}

/// Device numbers in use in one object.
pub(crate) struct Numbers {
    pub(crate) from: ObjId,
    pub(crate) devname: Vec<u8>,
    /// Whether a device has the number.
    pub(crate) taken: Vec<bool>,
    /// Where the search for a free number starts.
    pub(crate) start: u32,
    /// Whether all numbers below `start` are taken, so that the next search can go on
    /// from there.
    pub(crate) lasting: bool,
}

/// What is asked about the nets of an object, by net number (not for global nets).
#[derive(Default)]
pub(crate) struct Names {
    pub(crate) labels: HashMap<i32, LabRef>,
    pub(crate) subnets: HashMap<i32, i32>,
}

impl Names {
    fn new(cx: &Cx, o: ObjId) -> Names {
        let mut n = Names::default();
        let polys = cx.polys(o).map(|p| (cx.pg(p), None));
        let labels = cx.labels(o).filter_map(|l| cx.lent(l));
        for (g, label) in polys.chain(labels.map(|e| (e.g, Some(e.label)))) {
            let Some(g) = cx.gref(g) else { continue };
            if g.list.is_empty() {
                n.subnets.entry(g.id).or_insert(-1);
            }
            for b in &g.list {
                n.subnets.entry(b.netid).or_insert(b.subnetid);
            }
            let Some(label) = label else { continue };
            for id in g.netids() {
                let old = n.labels.entry(id).or_insert(label);
                if !cx.label_font_first(*old) && cx.label_font_first(label) {
                    *old = label;
                }
            }
        }
        n
    }
}

/// The entries of one label, which are next to each other in the list.
struct Group {
    label: LabRef,
    first: usize,
}

#[derive(Default)]
struct Places {
    /// In list order.
    groups: Vec<Group>,
    by_label: HashMap<LabRef, usize>,
    /// The last label entry.
    tail: Option<usize>,
    /// Indices into `groups`.
    labels: HashMap<(i32, i32), Vec<usize>>,
    by_poly: HashMap<(ObjId, usize), usize>,
    polys: HashMap<(i32, i32), Vec<usize>>,
    /// Polygon entries with a segment that covers many cells.
    large: Vec<usize>,
}

fn cell(v: i32) -> i32 {
    v.div_euclid(CELL)
}

/// The cells of `a`, or `None` if there are many.
fn cells(a: Area) -> Option<impl Iterator<Item = (i32, i32)>> {
    let (x0, y0, x1, y1) = (cell(a[0]), cell(a[1]), cell(a[2]), cell(a[3]));
    ((x1 - x0 + 1) * (y1 - y0 + 1) <= MAX_CELLS)
        .then(|| (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
}

/// The boxes of a polygon's segments.
fn segments(pts: &[Point], margin: i32) -> impl Iterator<Item = Area> + '_ {
    let n = pts.len();
    (0..end_point(n)).map(move |k| {
        let (a, b) = (pt(pts, k), pt(pts, k + next_point(n)));
        [
            i32::from(a.x.min(b.x)) - margin,
            i32::from(a.y.min(b.y)) - margin,
            i32::from(a.x.max(b.x)) + margin,
            i32::from(a.y.max(b.y)) + margin,
        ]
    })
}

impl Places {
    fn add_label(&mut self, label: LabRef, entry: usize, pos: Point) {
        let n = self.groups.len();
        self.groups.push(Group {
            label,
            first: entry,
        });
        self.by_label.insert(label, n);
        let at = (cell(pos.x.into()), cell(pos.y.into()));
        self.labels.entry(at).or_default().push(n);
    }

    fn add_poly(&mut self, poly: (ObjId, usize), entry: usize, pts: &[Point]) {
        self.by_poly.insert(poly, entry);
        for a in segments(pts, REACH) {
            match cells(a) {
                Some(c) => {
                    for at in c {
                        self.polys.entry(at).or_default().push(entry);
                    }
                }
                None => self.large.push(entry),
            }
        }
    }

    /// What `from` has in the cells of `areas`; `None` if that is no less work than
    /// looking at everything.
    fn near(
        from: &HashMap<(i32, i32), Vec<usize>>,
        areas: impl Iterator<Item = Area>,
    ) -> Option<Vec<usize>> {
        let mut out = Vec::new();
        for (n, a) in areas.enumerate() {
            if n as i32 > MAX_CELLS {
                return None;
            }
            for at in cells(a)? {
                out.extend(from.get(&at).into_iter().flatten());
            }
        }
        Some(out)
    }
}

impl Cx<'_> {
    /// `f` of the nets of `o` by number, if they are kept and can tell about `netid`.
    pub(crate) fn names<T>(&self, netid: i32, o: ObjId, f: impl Fn(&Names) -> T) -> Option<T> {
        let names = self.found.names.as_ref().filter(|_| netid >= 0)?;
        let mut names = names.borrow_mut();
        Some(f(names.entry(o).or_insert_with(|| Names::new(self, o))))
    }

    /// Keep the elements by position until [`Self::end_index`].
    pub(crate) fn start_index(&mut self) {
        self.found.places = Some(HashMap::new());
    }

    pub(crate) fn end_index(&mut self) {
        self.found.places = None;
    }

    /// The index of the object `o`, made on first use.
    fn places(&mut self, o: ObjId) -> Option<&mut Places> {
        if !self.found.places.as_ref()?.contains_key(&o) {
            let mut p = Places::default();
            for l in self.labels(o) {
                let Some(e) = self.lent(l) else { continue };
                if p.groups.last().map(|g| g.label) != Some(e.label) {
                    p.add_label(e.label, l, self.label_pos(e.label));
                }
                p.tail = Some(l);
            }
            for i in self.polys(o) {
                if let Some(e) = self.n.pents.get(i) {
                    p.add_poly(e.poly, i, self.points(e.poly));
                }
            }
            self.found.places.as_mut()?.insert(o, p);
        }
        self.found.places.as_mut()?.get_mut(&o)
    }

    /// Where a new entry of `label` goes in the list of `o`, if it is the label's first:
    /// after the entry returned. `None`: not known, the list has to be searched.
    pub(crate) fn new_label_after(&mut self, o: ObjId, label: LabRef) -> Option<Option<usize>> {
        let p = self.places(o)?;
        (!p.by_label.contains_key(&label)).then_some(p.tail)
    }

    /// Entry `id` has been linked into the list of `o`.
    pub(crate) fn index_label(&mut self, o: ObjId, id: usize) {
        if let Some(n) = &mut self.found.names {
            n.get_mut().remove(&o);
        }
        let Some(e) = self.lent(id).copied() else {
            return;
        };
        let max = self.gref(e.g).map_or(0, GList::max);
        if let Some(m) = self.found.netmax.get_mut().get_mut(&o) {
            *m = max.max(*m);
        }
        let pos = self.label_pos(e.label);
        let after = e.next.and_then(|n| self.lent(n)).map(|n| n.label);
        let Some(p) = self.found.places.as_mut().and_then(|p| p.get_mut(&o)) else {
            return;
        };
        match p.by_label.get(&e.label).and_then(|&g| p.groups.get_mut(g)) {
            Some(g) => {
                if e.next == Some(g.first) && after == Some(e.label) {
                    g.first = id;
                }
            }
            None => p.add_label(e.label, id, pos),
        }
        if e.next.is_none() {
            p.tail = Some(id);
        }
    }

    /// The entry of `poly` in the list of `o`.
    pub(crate) fn poly_entry(&mut self, o: ObjId, poly: (ObjId, usize)) -> Option<usize> {
        if let Some(p) = self.places(o) {
            return p.by_poly.get(&poly).copied();
        }
        let found = self
            .polys(o)
            .find(|&p| self.n.pents.get(p).is_some_and(|e| e.poly == poly));
        found
    }

    /// Entry `id` is the new head of the polygon list of `o`.
    pub(crate) fn index_poly(&mut self, o: ObjId, id: usize) {
        let Some(e) = self.n.pents.get(id).copied() else {
            return;
        };
        let max = self.gref(e.g).map_or(0, GList::max);
        if let Some(m) = self.found.netmax.get_mut().get_mut(&o) {
            *m = max.max(*m);
        }
        if self.found.places.is_some() {
            let pts = self.poly_points(e.poly);
            if let Some(p) = self.found.places.as_mut().and_then(|p| p.get_mut(&o)) {
                p.add_poly(e.poly, id, &pts);
            }
        }
    }

    /// The label entries of `pschem` that a walk of the list in `cschem` for the instance
    /// `cinst` stops at, in list order: of a label with values per instance only the one
    /// for `cinst`. At least those within reach of the polyline or point `near`.
    pub(crate) fn labels_near(
        &mut self,
        pschem: ObjId,
        cschem: ObjId,
        cinst: Option<InstRef>,
        near: &[Point],
    ) -> Vec<usize> {
        let starts: Option<Vec<(usize, LabRef)>> = self.places(pschem).and_then(|p| {
            let mut g = Places::near(&p.labels, segments(near, REACH))?;
            g.sort_unstable();
            g.dedup();
            let group = |&i: &usize| p.groups.get(i).map(|g| (g.first, g.label));
            Some(g.iter().filter_map(group).collect())
        });
        let mut out = Vec::new();
        let mut walk = |start: Option<usize>, only: Option<LabRef>| {
            let mut done: Option<LabRef> = None;
            for l in self.labels_from(start) {
                let Some(e) = self.lent(l) else { break };
                if only.is_some_and(|o| o != e.label) {
                    break;
                }
                if done == Some(e.label) {
                    continue;
                }
                done = None;
                if e.cschem != cschem || (e.cinst.is_some() && e.cinst != cinst) {
                    continue;
                }
                out.push(l);
                if e.cinst.is_some() {
                    done = Some(e.label);
                }
            }
        };
        match starts {
            Some(s) => s.into_iter().for_each(|(l, lab)| walk(Some(l), Some(lab))),
            None => walk(self.labels_head(pschem), None),
        }
        out
    }

    /// The polygon entries of `pschem` that are in `cschem`, in list order; at least
    /// those within reach of the polyline or point `near`.
    pub(crate) fn polys_near(
        &mut self,
        pschem: ObjId,
        cschem: ObjId,
        near: &[Point],
    ) -> Vec<usize> {
        let found = self.places(pschem).and_then(|p| {
            let mut v = Places::near(&p.polys, segments(near, 0))?;
            v.extend(&p.large);
            // new entries go to the head of the list
            v.sort_unstable_by(|a, b| b.cmp(a));
            v.dedup();
            Some(v)
        });
        let mut v = found.unwrap_or_else(|| self.poly_list(pschem));
        v.retain(|&p| self.n.pents.get(p).is_some_and(|e| e.cschem == cschem));
        v
    }
}
