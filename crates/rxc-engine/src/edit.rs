// SPDX-License-Identifier: MIT
//! Element creation and editing on the current object.
//!
//! Ported from xcircuit src/elements.c (new_label, new_polygon, new_spline, new_arc,
//! new_objinst, labeldefaults, polydefaults, arcdefaults, splinedefaults, join,
//! setendpoint, neartest), src/events.c (elemrotate, elementrotate, elhflip, elvflip,
//! elementflip, elementvflip, placeselects, createcopies, delete_element,
//! standard_element_delete, xc_raise, xc_lower, xc_top, xc_bottom) and src/menucalls.c
//! (setcolor, setelementstyle, setwwidth, setosize, changetextscale, setfont).

use crate::{
    EResult, Engine, Handle, InstRef, COPY_MODE, ETEXT_MODE, MOVE_MODE, NORMAL_MODE, TEXT_MODE,
};
use rxc_geom::transform_points;
use rxc_model::params::ExprEval;
use rxc_model::*;

/// Normalize an angle in degrees into (0, 360) as the C rotation loops do.
fn wrap_rot(mut r: f32) -> f32 {
    if !r.is_finite() {
        return 0.0;
    }
    r %= 360.0;
    while r >= 360.0 {
        r -= 360.0;
    }
    while r <= 0.0 {
        r += 360.0;
    }
    r
}

impl Engine {
    // ------------------------------------------------------------ constructors

    /// `polydefaults` + points: a new polygon with the current style, color and width.
    pub fn new_polygon(&self, points: Vec<Point>) -> Element {
        Element::new(
            self.settings.color,
            Kind::Polygon(Polygon {
                style: self.settings.style & !UNCLOSED,
                width: self.settings.linewidth,
                points,
            }),
        )
    }

    /// `arcdefaults` with a circular radius (`new_arc`).
    pub fn new_arc(&self, radius: i16, center: Point) -> Element {
        let mut a = Arc {
            style: self.settings.style,
            width: self.settings.linewidth,
            radius,
            yaxis: radius,
            angle1: 0.0,
            angle2: 360.0,
            position: center,
            points: Vec::new(),
        };
        a.calc();
        Element::new(self.settings.color, Kind::Arc(a))
    }

    /// `splinedefaults` + control points (`new_spline`).
    pub fn new_spline(&self, ctrl: [Point; 4]) -> Element {
        let mut s = Spline {
            style: self.settings.style,
            width: self.settings.linewidth,
            ctrl,
            points: [FPoint::default(); rxc_geom::INTSEGS],
        };
        s.calc();
        Element::new(self.settings.color, Kind::Spline(s))
    }

    /// `labeldefaults` + string (`new_label`): the string starts with the current font
    /// unless it starts with a font itself.
    pub fn new_label(&self, parts: Vec<StringPart>, pin: u8, pos: Point) -> Element {
        let mut string = Vec::new();
        if !matches!(parts.first(), Some(StringPart::Font(_))) {
            string.push(StringPart::Font(self.settings.psfont as i32));
        }
        string.extend(parts);
        let color = match pin {
            LOCAL => LOCALPINCOLOR,
            GLOBAL => GLOBALPINCOLOR,
            INFO => INFOLABELCOLOR,
            _ => self.settings.color,
        };
        Element::new(
            color,
            Kind::Label(Label {
                position: pos,
                rotation: 0.0,
                scale: self.settings.textscale,
                anchor: self.settings.anchor,
                pin,
                string,
            }),
        )
    }

    /// `NameToObject(name, &inst, FALSE)`: the library object named `name` (with or
    /// without technology prefix) and its library instance.
    pub fn name_to_object(&self, name: &str) -> Option<(ObjId, Instance)> {
        let notech = !name.contains("::");
        let mut ret: Option<(ObjId, Instance)> = None;
        let mut preferred = false;
        for l in &self.doc.libs {
            for (inst, _) in &l.instlist {
                let full = self.doc.name(inst.thisobject);
                let cmp = if notech { canonical_name(full) } else { full };
                if cmp == name && (ret.is_none() || !preferred) {
                    ret = Some((inst.thisobject, inst.clone()));
                    preferred = self
                        .doc
                        .obj(inst.thisobject)
                        .and_then(|o| o.technology())
                        .and_then(|t| self.doc.technology(t))
                        .is_some_and(|t| t.flags & TECH_PREFER != 0);
                }
            }
        }
        ret
    }

    // Ported from xcircuit src/schema.c (NameToObject, NameToPageObject)
    /// `NameToObject(name, &inst, dopages)` returning the instance: a library instance
    /// (`InstRef::Lib`) or, with `dopages`, the instance of the page of that name.
    pub fn name_to_inst(&self, name: &str, dopages: bool) -> Option<crate::InstRef> {
        let notech = !name.contains("::");
        let mut ret = None;
        let mut preferred = false;
        for (li, l) in self.doc.libs.iter().enumerate() {
            for (idx, (inst, _)) in l.instlist.iter().enumerate() {
                let full = self.doc.name(inst.thisobject);
                let cmp = if notech { canonical_name(full) } else { full };
                if cmp == name && (ret.is_none() || !preferred) {
                    ret = Some(crate::InstRef::Lib { lib: li, idx });
                    preferred = self
                        .doc
                        .obj(inst.thisobject)
                        .and_then(|o| o.technology())
                        .and_then(|t| self.doc.technology(t))
                        .is_some_and(|t| t.flags & TECH_PREFER != 0);
                }
            }
        }
        if ret.is_some() || !dopages {
            return ret;
        }
        self.page_by_name(name).map(crate::InstRef::Page)
    }

    /// `new_objinst`: a copy of library instance `src` at `pos` (`instcopy`).
    pub fn new_instance(&self, src: &Instance, pos: Point) -> Element {
        let mut i = src.clone();
        i.position = pos;
        Element::new(self.settings.color, Kind::Instance(i))
    }

    /// Add an element to the current object (`NEW_*` + `calcbboxvalues` +
    /// `updatepagebounds` + `incr_changes`). Returns its handle.
    pub fn add_to_top(&mut self, mut e: Element, ev: &mut dyn ExprEval) -> EResult<Handle> {
        let obj = self.top_obj().ok_or("No current object")?;
        if let Kind::Instance(i) = &mut e.kind {
            rxc_text::bbox::calcbboxinst(&mut self.doc, i, ev);
        }
        let (h, _) = self.push_part(obj, e);
        self.calcbbox_top(ev);
        self.incr_changes(obj);
        Ok(h)
    }

    // ------------------------------------------------------------ rotate / flip

    /// `elemrotate` for polygons, arcs and splines.
    fn elemrotate(e: &mut Element, direction: f32, pos: Point) {
        let neg = Point::new(pos.x.wrapping_neg(), pos.y.wrapping_neg());
        let rot = |pts: &[Point]| -> Vec<Point> {
            let t = transform_points(pts, neg, 1.0, 0.0);
            transform_points(&t, pos, 1.0, direction)
        };
        match &mut e.kind {
            Kind::Arc(a) => {
                a.angle1 -= direction;
                a.angle2 -= direction;
                if a.angle1 >= 360.0 {
                    a.angle1 -= 360.0;
                    a.angle2 -= 360.0;
                } else if a.angle2 <= 0.0 {
                    a.angle1 += 360.0;
                    a.angle2 += 360.0;
                }
                if let Some(p) = rot(&[a.position]).first() {
                    a.position = *p;
                }
                a.calc();
            }
            Kind::Spline(s) => {
                let r = rot(&s.ctrl);
                for (c, n) in s.ctrl.iter_mut().zip(r) {
                    *c = n;
                }
                s.calc();
            }
            Kind::Polygon(p) => p.points = rot(&p.points),
            _ => {}
        }
    }

    /// `elementrotate`: rotate the selection (or the element at the cursor) by
    /// `direction` degrees about `pos`; single instances and labels rotate in place.
    pub fn rotate_selection(&mut self, direction: f32, pos: Point, ev: &mut dyn ExprEval) {
        let preselected = !self.sel.is_empty();
        if !self.checkselect(crate::ALL_TYPES, ev) {
            return;
        }
        let single = self.sel.len() == 1;
        let in_lib = self
            .top_obj()
            .is_some_and(|o| self.doc.libs.iter().any(|l| l.page == Some(o)));
        let neg = Point::new(pos.x.wrapping_neg(), pos.y.wrapping_neg());
        let around = |p: Point| -> Point {
            let t = transform_points(&[p], neg, 1.0, 0.0);
            transform_points(&t, pos, 1.0, direction)
                .first()
                .copied()
                .unwrap_or(p)
        };
        for i in self.sel.clone() {
            let Some(e) = self.top_part_mut(i) else {
                continue;
            };
            match &mut e.kind {
                Kind::Instance(inst) => {
                    if in_lib {
                        continue;
                    }
                    inst.rotation = wrap_rot(inst.rotation + direction);
                    if !single {
                        inst.position = around(inst.position);
                    }
                }
                Kind::Label(l) => {
                    l.rotation = wrap_rot(l.rotation + direction);
                    if !single {
                        l.position = around(l.position);
                    }
                }
                Kind::Graphic(g) => {
                    g.rotation = wrap_rot(g.rotation + direction);
                    if !single {
                        g.position = around(g.position);
                    }
                }
                Kind::Path(p) => {
                    for q in &mut p.parts {
                        Self::elemrotate(q, direction, pos);
                    }
                }
                _ => Self::elemrotate(e, direction, pos),
            }
        }
        if (self.eventmode == NORMAL_MODE || self.eventmode == crate::CATALOG_MODE) && !preselected
        {
            self.unselect_all();
        }
        self.calcbbox_top(ev);
    }

    fn elflip(e: &mut Element, at: i16, horizontal: bool) {
        let m = |v: i16| ((at as i32) * 2 - v as i32) as i16;
        match &mut e.kind {
            Kind::Polygon(p) => {
                for q in &mut p.points {
                    if horizontal {
                        q.x = m(q.x);
                    } else {
                        q.y = m(q.y);
                    }
                }
            }
            Kind::Arc(a) => {
                if horizontal {
                    let t = 180.0 - a.angle1;
                    a.angle1 = 180.0 - a.angle2;
                    a.angle2 = t;
                    if a.angle2 < 0.0 {
                        a.angle1 += 360.0;
                        a.angle2 += 360.0;
                    }
                    a.position.x = m(a.position.x);
                } else {
                    let t = 360.0 - a.angle1;
                    a.angle1 = 360.0 - a.angle2;
                    a.angle2 = t;
                    if a.angle1 >= 360.0 {
                        a.angle1 -= 360.0;
                        a.angle2 -= 360.0;
                    }
                    a.position.y = m(a.position.y);
                }
                a.radius = a.radius.wrapping_neg();
                a.calc();
            }
            Kind::Spline(s) => {
                for c in &mut s.ctrl {
                    if horizontal {
                        c.x = m(c.x);
                    } else {
                        c.y = m(c.y);
                    }
                }
                s.calc();
            }
            _ => {}
        }
    }

    /// `elementflip` (horizontal) / `elementvflip` (vertical) about `pos`.
    pub fn flip_selection(&mut self, horizontal: bool, pos: Point, ev: &mut dyn ExprEval) {
        let preselected = !self.sel.is_empty();
        if !self.checkselect(crate::ALL_TYPES, ev) {
            return;
        }
        let single = self.sel.len() == 1;
        let in_lib = self
            .top_obj()
            .is_some_and(|o| self.doc.libs.iter().any(|l| l.page == Some(o)));
        let m = |at: i16, v: i16| ((at as i32) * 2 - v as i32) as i16;
        for i in self.sel.clone() {
            let Some(e) = self.top_part_mut(i) else {
                continue;
            };
            match &mut e.kind {
                Kind::Label(l) => {
                    if horizontal {
                        if l.anchor & (RIGHT | NOTLEFT) != NOTLEFT {
                            l.anchor ^= RIGHT | NOTLEFT;
                        }
                        if !single {
                            l.position.x = m(pos.x, l.position.x);
                        }
                    } else {
                        if l.anchor & (TOP | NOTBOTTOM) != NOTBOTTOM {
                            l.anchor ^= TOP | NOTBOTTOM;
                        }
                        if !single {
                            l.position.y = m(pos.y, l.position.y);
                        }
                    }
                }
                Kind::Graphic(g) => {
                    g.scale = -g.scale;
                    if horizontal {
                        if !single {
                            g.position.x = m(pos.x, g.position.x);
                        }
                    } else {
                        g.rotation += 180.0;
                        while g.rotation >= 360.0 {
                            g.rotation -= 360.0;
                        }
                        if !single {
                            g.position.y = m(pos.y, g.position.y);
                        }
                    }
                }
                Kind::Instance(inst) => {
                    if in_lib {
                        continue;
                    }
                    inst.scale = -inst.scale;
                    if horizontal {
                        if !single {
                            inst.position.x = m(pos.x, inst.position.x);
                        }
                    } else {
                        inst.rotation += 180.0;
                        while inst.rotation >= 360.0 {
                            inst.rotation -= 360.0;
                        }
                        if !single {
                            inst.position.y = m(pos.y, inst.position.y);
                        }
                    }
                }
                Kind::Path(p) => {
                    for q in &mut p.parts {
                        Self::elflip(q, if horizontal { pos.x } else { pos.y }, horizontal);
                    }
                }
                _ => Self::elflip(e, if horizontal { pos.x } else { pos.y }, horizontal),
            }
        }
        if (self.eventmode == NORMAL_MODE || self.eventmode == crate::CATALOG_MODE) && !preselected
        {
            self.unselect_all();
        }
        if self.eventmode == NORMAL_MODE {
            if let Some(o) = self.top_obj() {
                self.incr_changes(o);
            }
        }
        self.calcbbox_top(ev);
    }

    // ------------------------------------------------------------ move / copy / delete

    /// `placeselects(dx, dy, NULL)`: move the selected elements.
    pub fn move_selection(&mut self, dx: i16, dy: i16) {
        let add = |p: &mut Point| {
            p.x = p.x.wrapping_add(dx);
            p.y = p.y.wrapping_add(dy);
        };
        for i in self.sel.clone() {
            let Some(e) = self.top_part_mut(i) else {
                continue;
            };
            match &mut e.kind {
                Kind::Instance(x) => add(&mut x.position),
                Kind::Graphic(x) => add(&mut x.position),
                Kind::Label(x) => add(&mut x.position),
                Kind::Path(p) => {
                    for q in &mut p.parts {
                        movepoints(q, dx, dy);
                    }
                }
                _ => movepoints(e, dx, dy),
            }
        }
    }

    /// `createcopies`: duplicate the selected elements at the end of the current object
    /// and select the copies.
    pub fn copy_selection(&mut self, ev: &mut dyn ExprEval) -> Vec<Handle> {
        if self.sel.is_empty() {
            return Vec::new();
        }
        self.save = self.snap(self.save);
        let Some(obj) = self.top_obj() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut newsel = Vec::new();
        for i in self.sel.clone() {
            let Some(e) = self.doc.obj(obj).and_then(|o| o.parts.get(i)).cloned() else {
                continue;
            };
            let (h, idx) = self.push_part(obj, e);
            out.push(h);
            newsel.push(idx);
        }
        self.sel = newsel;
        let _ = ev;
        out
    }

    /// `delete_element` on the selection of the current object: removes the selected
    /// elements and returns them.
    pub fn delete_selection(&mut self, ev: &mut dyn ExprEval) -> Vec<(Handle, Shared<Element>)> {
        let Some(obj) = self.top_obj() else {
            return Vec::new();
        };
        let sel = std::mem::take(&mut self.sel);
        let removed = self.remove_parts(obj, &sel);
        if !removed.is_empty() {
            self.incr_changes(obj);
        }
        self.calcbbox_top(ev);
        removed
    }

    /// `deletebutton`: delete the selection (or the element at the cursor).
    pub fn delete_command(&mut self, ev: &mut dyn ExprEval) {
        if self.checkselect(crate::ALL_TYPES, ev) {
            self.delete_selection(ev);
        }
    }

    // ------------------------------------------------------------ stacking order

    /// `xc_raise`: raise every selected element one position.
    pub fn raise_selection(&mut self) {
        let Some(obj) = self.top_obj() else { return };
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        let mut order: Vec<usize> = (0..n).collect();
        let mut sel = self.sel.clone();
        let mut sorted: Vec<usize> = (0..sel.len()).collect();
        sorted.sort_by(|a, b| sel.get(*b).cmp(&sel.get(*a)));
        let mut limit = n.saturating_sub(1) as i64;
        for k in sorted {
            let Some(&s) = sel.get(k) else { continue };
            if (s as i64) < limit {
                order.swap(s, s + 1);
                if let Some(x) = sel.get_mut(k) {
                    *x += 1;
                }
            } else {
                limit = s as i64 - 1;
            }
        }
        self.reorder_parts(obj, &order);
        self.sel = sel;
    }

    /// `xc_lower`: lower every selected element one position.
    pub fn lower_selection(&mut self) {
        let Some(obj) = self.top_obj() else { return };
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        let mut order: Vec<usize> = (0..n).collect();
        let mut sel = self.sel.clone();
        let mut sorted: Vec<usize> = (0..sel.len()).collect();
        sorted.sort_by(|a, b| sel.get(*a).cmp(&sel.get(*b)));
        let mut limit = 0i64;
        for k in sorted {
            let Some(&s) = sel.get(k) else { continue };
            if (s as i64) > limit {
                order.swap(s, s - 1);
                if let Some(x) = sel.get_mut(k) {
                    *x -= 1;
                }
            } else {
                limit = s as i64 + 1;
            }
        }
        self.reorder_parts(obj, &order);
        self.sel = sel;
    }

    /// `element raise all` / `element lower all`: move the selection to the top or
    /// bottom of the drawing order, keeping its relative order.
    pub fn restack_selection(&mut self, to_top: bool) {
        let Some(obj) = self.top_obj() else { return };
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        let mut chosen: Vec<usize> = self.sel.clone();
        chosen.sort_unstable();
        chosen.dedup();
        let rest: Vec<usize> = (0..n).filter(|i| !chosen.contains(i)).collect();
        let order: Vec<usize> = if to_top {
            rest.iter().chain(chosen.iter()).copied().collect()
        } else {
            chosen.iter().chain(rest.iter()).copied().collect()
        };
        self.reorder_parts(obj, &order);
        self.sel = self
            .sel
            .iter()
            .filter_map(|s| order.iter().position(|o| o == s))
            .collect();
    }

    /// `exchange` (the "Exchange" function): swap the drawing order of the two selected
    /// elements, or move a single one to the top (or to the bottom if it is on top).
    // Ported from xcircuit src/events.c (exchange)
    pub fn exchange(&mut self, ev: &mut dyn ExprEval) -> bool {
        let pre = !self.sel.is_empty();
        if !self.checkselect(crate::ALL_TYPES, ev) {
            self.wprintf("Select 1 or 2 objects");
            return false;
        }
        let Some(obj) = self.top_obj() else {
            return false;
        };
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        match (self.sel.first().copied(), self.sel.get(1).copied()) {
            (Some(a), None) => self.restack_selection(a + 1 != n),
            (Some(a), Some(b)) if a < n && b < n => {
                let mut order: Vec<usize> = (0..n).collect();
                order.swap(a, b);
                self.reorder_parts(obj, &order);
            }
            _ => return false,
        }
        self.incr_changes(obj);
        if !pre {
            self.unselect_all();
        }
        true
    }

    /// `copyvirtual` (the "Virtual Copy" function): add each selected instance, with
    /// its parameters, rotation and scale, to the user library as a virtual instance.
    // Ported from xcircuit src/events.c (copyvirtual) and src/files.c (addtoinstlist)
    pub fn copyvirtual(&mut self, ev: &mut dyn ExprEval) -> bool {
        let mut created = Vec::new();
        for i in self.sel.clone() {
            if let Some(Kind::Instance(x)) = self.top_part(i).map(|e| e.kind.clone()) {
                created.push(x);
            }
        }
        if created.is_empty() {
            self.wprintf("No object instances selected for virtual copy!");
            return false;
        }
        let Some(user) = self.doc.libs.len().checked_sub(1) else {
            return false;
        };
        for mut x in created {
            rxc_text::bbox::calcbboxinst(&mut self.doc, &mut x, ev);
            if let Some(l) = self.doc.libs.get_mut(user) {
                l.instlist.push((x, true));
            }
        }
        self.unselect_all();
        self.compose_library(user, ev);
        true
    }

    // ------------------------------------------------------------ properties

    /// `setcolor`: color of the selected elements, or the default color.
    pub fn set_color(&mut self, cindex: i32) {
        if self.eventmode == TEXT_MODE || self.eventmode == ETEXT_MODE {
            return;
        }
        let sel = self.sel.clone();
        for &i in &sel {
            if let Some(e) = self.top_part_mut(i) {
                e.color = cindex;
            }
        }
        let cstr = if cindex == DEFAULTCOLOR {
            "inherit".to_string()
        } else {
            format!("{cindex:5}")
        };
        self.tag_call(&["color", "set", &cstr]);
        if sel.is_empty() {
            self.settings.color = cindex;
        }
    }

    /// `setelementstyle`: set style bits `value` under `mask` on the selected arcs,
    /// polygons, splines and paths, or on the default style. Returns the new style or -1.
    pub fn set_element_style(&mut self, value: u16, mask: u16, ev: &mut dyn ExprEval) -> i32 {
        let preselected = !self.sel.is_empty();
        if !preselected {
            let m = if value & BBOX != 0 {
                POLYGON
            } else {
                ARC | SPLINE | POLYGON | PATH
            };
            self.checkselect(m, ev);
        }
        let mut selected = false;
        let mut newstyle = 0u16;
        if !self.sel.is_empty() {
            if value & BBOX != 0 {
                if self.sel.len() != 1 {
                    self.wprintf("Choose only one polygon to be the bounding box");
                    return -1;
                }
                if self.sel_type(0) != POLYGON {
                    self.wprintf("Bounding box can only be a polygon");
                    return -1;
                }
                let me = self.sel.first().copied();
                let other = self.top_obj().and_then(|o| self.doc.obj(o)).and_then(|o| {
                    o.parts
                        .iter()
                        .position(|e| matches!(&e.kind, Kind::Polygon(p) if p.style & BBOX != 0))
                });
                if other.is_some() && other != me {
                    self.wprintf("Only one bounding box allowed per page");
                    return -1;
                }
            }
            for i in self.sel.clone() {
                let Some(e) = self.top_part(i).cloned() else {
                    continue;
                };
                let Some(old) = e.style() else { continue };
                if e.type_code() & (ARC | POLYGON | SPLINE | PATH) == 0 {
                    continue;
                }
                let ns = (old & !mask) | value;
                if ns != old {
                    if ns & NOBORDER != 0 && ns & FILLED == 0 {
                        self.wprintf("Must have either a border or filler");
                        continue;
                    }
                    if let Some(e) = self.top_part_mut(i) {
                        match &mut e.kind {
                            Kind::Arc(a) => a.style = ns,
                            Kind::Spline(s) => s.style = ns,
                            Kind::Polygon(p) => p.style = ns,
                            Kind::Path(p) => p.style = ns,
                            _ => {}
                        }
                        if mask & BBOX != 0 {
                            e.color = if value & BBOX != 0 {
                                BBOXCOLOR
                            } else {
                                DEFAULTCOLOR
                            };
                        }
                    }
                }
                newstyle = ns;
                selected = true;
            }
        }
        if !selected {
            newstyle = self.settings.style;
            if value & BBOX != 0 {
                self.wprintf("Cannot set default style to Bounding Box");
                return -1;
            } else if value & CLIPMASK != 0 {
                self.wprintf("Cannot set default style to Clip Mask");
                return -1;
            }
            newstyle = (newstyle & !mask) | value;
            if newstyle & NOBORDER != 0 && newstyle & FILLED == 0 {
                self.wprintf("Must have either a border or filler");
                return -1;
            }
            self.settings.style = newstyle;
        }
        if !preselected {
            self.unselect_all();
        }
        newstyle as i32
    }

    /// `setwwidth`: line width of the selected arcs, polygons, splines and paths (then
    /// deselect), or the default width.
    pub fn set_line_width(&mut self, w: f32) {
        if self.sel.is_empty() {
            self.settings.linewidth = w;
            return;
        }
        for i in self.sel.clone() {
            if let Some(e) = self.top_part_mut(i) {
                match &mut e.kind {
                    Kind::Arc(a) => a.width = w,
                    Kind::Polygon(p) => p.width = w,
                    Kind::Spline(s) => s.width = w,
                    Kind::Path(p) => p.width = w,
                    _ => {}
                }
            }
        }
        self.unselect_all();
    }

    /// `setosize`: scale of the selected instances (flips are kept).
    pub fn set_instance_scale(&mut self, s: f32) -> EResult<()> {
        let s = s.abs();
        if s == 0.0 || !s.is_finite() {
            self.wprintf("Illegal value");
            return Ok(());
        }
        for i in self.sel.clone() {
            if let Some(Kind::Instance(inst)) = self.top_part_mut(i).map(|e| &mut e.kind) {
                inst.scale = if inst.scale < 0.0 { -s } else { s };
            }
        }
        Ok(())
    }

    /// `changetextscale` (outside text edit mode): scale of the selected labels.
    pub fn set_text_scale(&mut self, s: f32) {
        for i in self.sel.clone() {
            if let Some(Kind::Label(l)) = self.top_part_mut(i).map(|e| &mut e.kind) {
                l.scale = s;
            }
        }
    }

    /// `setfont` on the selected labels (their first font part), or the default font.
    pub fn set_font(&mut self, font: usize) {
        if font >= self.doc.fonts.len() {
            self.wprintf("No such font");
            return;
        }
        let mut any = false;
        for i in self.sel.clone() {
            if let Some(Kind::Label(l)) = self.top_part_mut(i).map(|e| &mut e.kind) {
                any = true;
                match l.string.first_mut() {
                    Some(StringPart::Font(f)) => *f = font as i32,
                    _ => l.string.insert(0, StringPart::Font(font as i32)),
                }
            }
        }
        if !any {
            self.settings.psfont = font;
        }
    }

    /// `setanchoring`: anchor bits of the selected labels, or the default.
    pub fn set_anchoring(&mut self, bitfield: u16, value: u16) {
        if self.sel.is_empty() {
            self.settings.anchor &= !bitfield;
            self.settings.anchor |= value;
            return;
        }
        for i in self.sel.clone() {
            if let Some(Kind::Label(l)) = self.top_part_mut(i).map(|e| &mut e.kind) {
                if bitfield == PINVISIBLE && l.pin == 0 {
                    continue;
                }
                l.anchor &= !bitfield;
                l.anchor |= value;
            }
        }
    }

    // ------------------------------------------------------------ join

    fn endpoint(&self, e: &Element, end: bool) -> Option<Point> {
        match &e.kind {
            Kind::Polygon(p) => if end {
                p.points.last()
            } else {
                p.points.first()
            }
            .copied(),
            Kind::Spline(s) => Some(if end { s.ctrl[3] } else { s.ctrl[0] }),
            Kind::Arc(a) => {
                let q = if end {
                    a.points.last()
                } else {
                    a.points.first()
                }?;
                Some(Point::new((q.x + 0.5) as i16, (q.y + 0.5) as i16))
            }
            _ => None,
        }
    }

    /// `join`: join the selected polygons (into one polygon) or polygons, arcs and
    /// splines (into a path). Returns the handle of the new element.
    pub fn join_selection(&mut self, ev: &mut dyn ExprEval) -> Option<Handle> {
        let obj = self.top_obj()?;
        let mut numpolys = 0;
        let mut numlabels = 0;
        let mut allpolys = true;
        let (mut style, mut width, mut color) = (0u16, 1.0f32, DEFAULTCOLOR);
        let mut scount = Vec::new();
        let mut numpoints: usize = 1;
        for &i in &self.sel {
            let Some(e) = self.doc.obj(obj).and_then(|o| o.parts.get(i)) else {
                continue;
            };
            match &e.kind {
                Kind::Polygon(p) => {
                    style = p.style;
                    width = p.width;
                    color = e.color;
                    numpolys += 1;
                    numpoints += p.points.len().saturating_sub(1);
                    scount.push(i);
                }
                Kind::Spline(s) => {
                    style = s.style;
                    width = s.width;
                    color = e.color;
                    numpolys += 1;
                    allpolys = false;
                    scount.push(i);
                }
                Kind::Arc(a) => {
                    style = a.style;
                    width = a.width;
                    color = e.color;
                    numpolys += 1;
                    allpolys = false;
                    scount.push(i);
                }
                Kind::Label(_) => numlabels += 1,
                _ => {}
            }
        }
        if numpolys == 0 && numlabels == 0 {
            self.wprintf("No elements selected for joining.");
            return None;
        } else if numpolys == 1 || numlabels == 1 {
            self.wprintf("Only one element: nothing to join to.");
            return None;
        } else if numpolys > 1 && numlabels > 1 {
            self.wprintf("Selection mixes labels and line segments.  Ignoring.");
            return None;
        } else if numlabels > 0 {
            self.wprintf("Joining labels is not supported.");
            return None;
        }
        let part = |i: usize| self.doc.obj(obj).and_then(|o| o.parts.get(i)).cloned();
        let near = |a: Option<Point>, b: Option<Point>| match (a, b) {
            (Some(a), Some(b)) => {
                (a.x as i32 - b.x as i32).abs() <= 2 && (a.y as i32 - b.y as i32).abs() <= 2
            }
            _ => false,
        };
        let mut order: Vec<usize> = Vec::new();
        let mut direc: Vec<bool> = Vec::new();
        let mut found = false;
        for start in 0..numpolys {
            order = vec![scount.get(start).copied().unwrap_or(0)];
            direc = vec![false];
            let mut complete = true;
            for ordered in 0..numpolys - 1 {
                let last = part(order.get(ordered).copied().unwrap_or(0));
                let first = part(order.first().copied().unwrap_or(0));
                let end2 = last
                    .as_ref()
                    .and_then(|e| self.endpoint(e, !direc.get(ordered).copied().unwrap_or(false)));
                let beg2 = first
                    .as_ref()
                    .and_then(|e| self.endpoint(e, direc.first().copied().unwrap_or(false)));
                let mut matched = false;
                for &s in &scount {
                    if order.contains(&s) {
                        continue;
                    }
                    let es = part(s);
                    let beg = es.as_ref().and_then(|e| self.endpoint(e, false));
                    let end = es.as_ref().and_then(|e| self.endpoint(e, true));
                    if near(beg, end2) {
                        order.push(s);
                        direc.push(false);
                    } else if near(end, end2) {
                        order.push(s);
                        direc.push(true);
                    } else if near(beg, beg2) {
                        order.insert(0, s);
                        direc.insert(0, true);
                    } else if near(end, beg2) {
                        order.insert(0, s);
                        direc.insert(0, false);
                    } else {
                        continue;
                    }
                    matched = true;
                    break;
                }
                if !matched {
                    complete = false;
                    break;
                }
            }
            if complete {
                found = true;
                break;
            }
        }
        if !found {
            self.wprintf("Cannot join: Too many free endpoints");
            return None;
        }
        let newelem = if allpolys {
            let mut pts = Vec::with_capacity(numpoints);
            let mut lastpt = None;
            for (k, &i) in order.iter().enumerate() {
                let Some(Kind::Polygon(p)) = part(i).map(|e| e.into_inner().kind) else {
                    continue;
                };
                let n = p.points.len();
                if direc.get(k).copied().unwrap_or(false) {
                    for j in (1..n).rev() {
                        if let Some(q) = p.points.get(j) {
                            pts.push(*q);
                        }
                    }
                    lastpt = p.points.first().copied();
                } else {
                    for q in p.points.iter().take(n.saturating_sub(1)) {
                        pts.push(*q);
                    }
                    lastpt = p.points.last().copied();
                }
            }
            if let Some(l) = lastpt {
                pts.push(l);
            }
            Element::new(
                color,
                Kind::Polygon(Polygon {
                    style,
                    width,
                    points: pts,
                }),
            )
        } else {
            let mut path = Path {
                style,
                width,
                parts: Vec::new(),
            };
            for (k, &i) in order.iter().enumerate() {
                let Some(mut e) = part(i) else { continue };
                e.passed.clear();
                let rev = direc.get(k).copied().unwrap_or(false);
                match &mut e.kind {
                    Kind::Polygon(p) => {
                        if rev {
                            p.points.reverse();
                        }
                        path.parts.push(e.into_inner());
                    }
                    Kind::Spline(s) => {
                        if rev {
                            s.ctrl.reverse();
                            s.calc();
                        }
                        path.parts.push(e.into_inner());
                    }
                    Kind::Arc(a) => {
                        let mut a = a.clone();
                        if rev {
                            a.radius = a.radius.wrapping_neg();
                        }
                        rxc_format::reader::decompose_arc(&mut path, a, e.color, None);
                    }
                    _ => {}
                }
            }
            Element::new(color, Kind::Path(path))
        };
        let (h, _) = self.push_part(obj, newelem);
        let sel = std::mem::take(&mut self.sel);
        let del: Vec<usize> = if allpolys { sel } else { scount };
        self.remove_parts(obj, &del);
        if let Some(i) = self.index_of(obj, h) {
            self.sel = vec![i];
        }
        self.incr_changes(obj);
        self.calcbbox_top(ev);
        Some(h)
    }

    /// Unjoin the selected paths into their parts (`unjoin`).
    pub fn unjoin_selection(&mut self, ev: &mut dyn ExprEval) {
        let Some(obj) = self.top_obj() else { return };
        let mut paths = Vec::new();
        for &i in &self.sel {
            let Some(e) = self.doc.obj(obj).and_then(|o| o.parts.get(i)) else {
                continue;
            };
            if let Kind::Path(p) = &e.kind {
                paths.push((i, p.clone(), e.color));
            }
        }
        if paths.is_empty() {
            self.wprintf("No paths selected.");
            return;
        }
        let idxs: Vec<usize> = paths.iter().map(|p| p.0).collect();
        self.remove_parts(obj, &idxs);
        self.sel.clear();
        for (_, p, _) in paths {
            for e in p.parts {
                let (_, i) = self.push_part(obj, e);
                self.sel.push(i);
            }
        }
        self.incr_changes(obj);
        self.calcbbox_top(ev);
    }

    /// Whether the current editing mode allows pointer moves of the selection.
    pub fn is_drag_mode(&self) -> bool {
        self.eventmode == MOVE_MODE || self.eventmode == COPY_MODE
    }

    /// The top instance as an object instance value (for parameter lookups).
    pub fn top_instance(&mut self) -> Option<Instance> {
        match self.top {
            InstRef::Page(p) => self.doc.pages.get(p).and_then(|pg| pg.pageinst.clone()),
            InstRef::Elem { parent, handle } => {
                let i = self.index_of(parent, handle)?;
                self.doc
                    .obj(parent)
                    .and_then(|o| o.parts.get(i))
                    .and_then(|e| e.as_instance())
                    .cloned()
            }
            InstRef::Lib { lib, idx } => self
                .doc
                .libs
                .get(lib)
                .and_then(|l| l.instlist.get(idx))
                .map(|x| x.0.clone()),
            InstRef::LibPage(_) => {
                let t = self.top;
                self.instance(t)
            }
        }
    }
}

/// `movepoints` for polygons, splines and arcs.
pub fn movepoints(e: &mut Element, dx: i16, dy: i16) {
    match &mut e.kind {
        Kind::Polygon(p) => {
            for q in &mut p.points {
                q.x = q.x.wrapping_add(dx);
                q.y = q.y.wrapping_add(dy);
            }
        }
        Kind::Spline(s) => {
            for q in &mut s.ctrl {
                q.x = q.x.wrapping_add(dx);
                q.y = q.y.wrapping_add(dy);
            }
            for q in &mut s.points {
                q.x += dx as f32;
                q.y += dy as f32;
            }
        }
        Kind::Arc(a) => {
            a.position.x = a.position.x.wrapping_add(dx);
            a.position.y = a.position.y.wrapping_add(dy);
            for q in &mut a.points {
                q.x += dx as f32;
                q.y += dy as f32;
            }
        }
        _ => {}
    }
}

/// `GetCanonicalName`: the name without its technology prefix.
pub fn canonical_name(name: &str) -> &str {
    match name.find("::") {
        Some(p) => name.get(p + 2..).unwrap_or(name),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::*;
    use crate::*;
    use rxc_model::params::NoEval;

    fn poly(e: &mut Engine, pts: &[(i16, i16)]) -> Handle {
        let el = e.new_polygon(pts.iter().map(|&(x, y)| Point::new(x, y)).collect());
        e.add_to_top(el, &mut NoEval).unwrap()
    }

    fn points(e: &mut Engine, h: Handle) -> Vec<Point> {
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.doc.obj(o).unwrap().parts[i]
            .as_polygon()
            .unwrap()
            .points
            .clone()
    }

    #[test]
    fn make_move_copy_delete() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        let h = poly(&mut e, &[(-500, -500), (-400, -500)]);
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 13);
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        e.move_selection(50, 25);
        assert_eq!(
            points(&mut e, h),
            vec![Point::new(-450, -475), Point::new(-350, -475)]
        );
        let c = e.copy_selection(&mut NoEval);
        assert_eq!(c.len(), 1);
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 14);
        e.delete_selection(&mut NoEval);
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 13);
        assert!(e.sel.is_empty());
    }

    #[test]
    fn rotate_and_flip_instance() {
        let mut e = engine();
        let (_, src) = e.name_to_object("analog::capacitor").unwrap();
        let el = e.new_instance(&src, Point::new(-500, -700));
        let h = e.add_to_top(el, &mut NoEval).unwrap();
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        e.rotate_selection(90.0, Point::new(0, 0), &mut NoEval);
        let inst = e.doc.obj(o).unwrap().parts[i]
            .as_instance()
            .unwrap()
            .clone();
        assert_eq!(inst.rotation, 90.0);
        assert_eq!(inst.position, Point::new(-500, -700));
        e.flip_selection(true, Point::new(0, 0), &mut NoEval);
        let inst = e.doc.obj(o).unwrap().parts[i]
            .as_instance()
            .unwrap()
            .clone();
        assert_eq!(inst.scale, -1.0);
        assert_eq!(inst.bbox.lowerleft, Point::new(-32, -64));
    }

    #[test]
    fn rotate_polygon_about_point() {
        let mut e = engine();
        let h = poly(&mut e, &[(10, 0), (20, 0)]);
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        e.rotate_selection(90.0, Point::new(0, 0), &mut NoEval);
        let p = points(&mut e, h);
        assert_eq!(p[0].x, 0);
        assert_eq!(p[0].y.abs(), 10);
    }

    #[test]
    fn join_polygons() {
        let mut e = engine();
        let a = poly(&mut e, &[(0, 0), (10, 0)]);
        let b = poly(&mut e, &[(10, 0), (10, 10)]);
        let o = e.top_obj().unwrap();
        let (ia, ib) = (e.index_of(o, a).unwrap(), e.index_of(o, b).unwrap());
        e.set_selection(vec![ia, ib]);
        let h = e.join_selection(&mut NoEval).unwrap();
        assert_eq!(
            points(&mut e, h),
            vec![Point::new(0, 0), Point::new(10, 0), Point::new(10, 10)]
        );
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 13);
    }

    #[test]
    fn raise_lower() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        let hs = e.handles(o);
        e.set_selection(vec![0]);
        e.raise_selection();
        assert_eq!(e.index_of(o, hs[0]), Some(1));
        assert_eq!(e.sel, vec![1]);
        e.lower_selection();
        assert_eq!(e.index_of(o, hs[0]), Some(0));
        e.restack_selection(true);
        assert_eq!(e.index_of(o, hs[0]), Some(11));
    }

    #[test]
    fn styles_colors_widths() {
        let mut e = engine();
        let h = poly(&mut e, &[(0, 0), (10, 0)]);
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        assert!(e.set_element_style(DASHED, DASHED | DOTTED | NOBORDER, &mut NoEval) >= 0);
        assert_eq!(
            e.doc.obj(o).unwrap().parts[i].style().unwrap() & DASHED,
            DASHED
        );
        assert_eq!(e.settings.style, UNCLOSED);
        e.set_color(2);
        assert_eq!(e.doc.obj(o).unwrap().parts[i].color, 2);
        e.set_line_width(4.0);
        assert!(e.sel.is_empty());
        assert_eq!(e.settings.linewidth, 1.0);
        e.set_line_width(3.0);
        assert_eq!(e.settings.linewidth, 3.0);
        assert_eq!(
            e.set_element_style(NOBORDER, DASHED | DOTTED | NOBORDER, &mut NoEval),
            -1
        );
    }

    #[test]
    fn labels() {
        let mut e = engine();
        let el = e.new_label(
            vec![StringPart::Text(b"x".to_vec())],
            LOCAL,
            Point::new(1, 2),
        );
        let h = e.add_to_top(el, &mut NoEval).unwrap();
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        e.set_selection(vec![i]);
        e.set_anchoring(RIGHT | NOTLEFT, RIGHT | NOTLEFT);
        e.set_text_scale(2.0);
        let l = e.doc.obj(o).unwrap().parts[i].as_label().unwrap().clone();
        assert_eq!(l.anchor & RIGHT, RIGHT);
        assert_eq!(l.scale, 2.0);
        assert_eq!(e.doc.obj(o).unwrap().parts[i].color, LOCALPINCOLOR);
        assert!(matches!(l.string[0], StringPart::Font(_)));
    }
}
