// SPDX-License-Identifier: MIT
//! Object and instance parameters.
//!
//! Ported from xcircuit src/parameter.c (copyparams, match_instance_param,
//! makefloatparam, makestringparam, makeexprparam, free_object_param) and
//! src/tclxcircuit.c (SetParameterValue).

use crate::{EResult, Engine, Handle};
use rxc_model::*;

impl Engine {
    /// The instance element `h` of the current object.
    fn instance_mut(&mut self, h: Handle) -> Option<&mut Instance> {
        let o = self.top_obj()?;
        let i = self.index_of(o, h)?;
        match self
            .doc
            .obj_mut(o)
            .and_then(|ob| ob.parts.get_mut(i))
            .map(|e| &mut e.kind)
        {
            Some(Kind::Instance(inst)) => Some(inst),
            _ => None,
        }
    }

    /// `copyparams(inst, inst)` then set the instance value of `key` on instance `h`
    /// (`parameter set`). `value` must have the parameter's type.
    pub fn set_instance_param(&mut self, h: Handle, key: &str, value: ParamValue) -> EResult<()> {
        let obj = self
            .instance_mut(h)
            .map(|i| i.thisobject)
            .ok_or("Not an object instance")?;
        let defaults = self
            .doc
            .obj(obj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let def = defaults.iter().find(|p| p.key == key).cloned();
        let inst = self.instance_mut(h).ok_or("Not an object instance")?;
        if !inst.params.iter().any(|p| p.key == key) {
            let Some(def) = def.clone() else {
                return Err(format!("Invalid key {}", rxc_model_quote(key)));
            };
            let _ = def;
            for d in &defaults {
                match inst.params.iter().position(|p| p.key == d.key) {
                    None => inst.params.insert(0, d.clone()),
                    Some(k) => {
                        if d.value.type_code() == XC_EXPR
                            && inst
                                .params
                                .get(k)
                                .is_some_and(|p| p.value.type_code() != XC_EXPR)
                        {
                            inst.params.remove(k);
                        }
                    }
                }
            }
        } else if let Some(d) = def.as_ref().filter(|d| d.value.type_code() == XC_EXPR) {
            inst.params.retain(|p| p.key != key);
            inst.params.insert(0, d.clone());
        }
        if let Some(p) = inst.params.iter_mut().find(|p| p.key == key) {
            p.value = value;
        }
        Ok(())
    }

    /// Add a parameter to object `obj` (`makefloatparam`, `makestringparam`,
    /// `makeexprparam`). Fails if the key exists.
    pub fn make_object_param(
        &mut self,
        obj: ObjId,
        key: &str,
        which: u8,
        value: ParamValue,
    ) -> EResult<()> {
        let o = self.doc.obj_mut(obj).ok_or("No such object")?;
        if o.params.iter().any(|p| p.key == key) {
            return Err(format!("There is already a parameter named {key}!"));
        }
        o.params.insert(
            0,
            OParam {
                key: key.to_string(),
                which,
                value,
            },
        );
        self.incr_changes(obj);
        Ok(())
    }

    /// `free_object_param`: remove parameter `key` from `obj` and from the elements and
    /// instances that use it.
    pub fn delete_object_param(&mut self, obj: ObjId, key: &str) -> EResult<()> {
        let o = self.doc.obj_mut(obj).ok_or("No such object")?;
        let n = o.params.len();
        o.params.retain(|p| p.key != key);
        if o.params.len() == n {
            return Err("Invalid parameter key".into());
        }
        for e in &mut o.parts {
            e.passed.retain(|p| p.key != key);
            if let Kind::Label(l) = &mut e.kind {
                let mut out = Vec::with_capacity(l.string.len());
                let mut skip = false;
                for s in l.string.drain(..) {
                    match &s {
                        StringPart::ParamStart(k) if k == key => skip = true,
                        StringPart::ParamEnd if skip => skip = false,
                        _ if skip => {}
                        _ => out.push(s),
                    }
                }
                l.string = out;
            }
        }
        for ob in &mut self.doc.objects {
            for e in &mut ob.parts {
                if let Kind::Instance(i) = &mut e.kind {
                    if i.thisobject == obj {
                        i.params.retain(|p| p.key != key);
                    }
                }
            }
        }
        self.incr_changes(obj);
        Ok(())
    }
}

/// `getnumericalpkey`: the default key of a parameter type.
// Ported from xcircuit src/parameter.c (getnumericalpkey)
pub fn getnumericalpkey(mode: u8) -> &'static str {
    const KEYS: [&str; 15] = [
        "p_gps", "p_str", "p_xps", "p_yps", "p_sty", "p_jst", "p_an1", "p_an2", "p_rad", "p_axs",
        "p_rot", "p_scl", "p_wid", "p_col", "p_bad",
    ];
    KEYS.get(mode as usize)
        .filter(|_| mode <= 13)
        .copied()
        .unwrap_or("p_bad")
}

/// `param_select`: the element types a parameter type applies to.
pub const PARAM_SELECT: [u16; 16] = [
    crate::ALL_TYPES,
    LABEL,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
    POLYGON | SPLINE | ARC | PATH,
    LABEL,
    ARC,
    ARC,
    ARC,
    ARC,
    LABEL | OBJINST,
    LABEL | OBJINST,
    POLYGON | SPLINE | ARC | PATH,
    crate::ALL_TYPES,
    crate::ALL_TYPES,
    POLYGON | SPLINE | LABEL | OBJINST | ARC,
];

impl Engine {
    /// The edit point of part `idx` from a selection box (its first cycle), as the C
    /// element's `cycle` field: (path part, point).
    fn elem_cycle(&self, idx: usize) -> Option<(usize, i32)> {
        let c = self.tool.selcycles.get(&idx)?;
        c.iter()
            .enumerate()
            .find_map(|(k, v)| v.first().map(|x| (k, x.number as i32)))
    }

    /// `makenumericalp(element, mode, key, cycle)`: make property `mode` of part `idx` of
    /// the current object a parameter (`key`, or the next free default key), with the
    /// element's value as the default. For a point position (`cycle` = point number, -1
    /// = the element's selected point or the whole element) the coordinate of that
    /// point, or of the whole element (made relative to its first point).
    // Ported from xcircuit src/parameter.c (makenumericalp)
    pub fn makenumericalp(&mut self, idx: usize, mode: u8, key: Option<&str>, cycle: i32) -> bool {
        let Some(obj) = self.top_obj() else {
            return false;
        };
        let Some(el) = self.top_part(idx).cloned() else {
            return false;
        };
        if el.type_code() == LABEL && mode == P_SUBSTRING {
            self.fprintf("Error: String parameter passed to makenumericalp()\n");
            return false;
        }
        let params = self
            .doc
            .obj(obj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        let ecycle = self.elem_cycle(idx);
        let is_point = mode == P_POSITION_X || mode == P_POSITION_Y;
        for ep in &el.passed {
            let Some(ops) = params.iter().find(|p| p.key == ep.key) else {
                continue;
            };
            if ops.which == mode {
                if is_point
                    && matches!(el.kind, Kind::Polygon(_) | Kind::Spline(_))
                    && ecycle.is_some()
                {
                    if cycle < 0 || ecycle.map(|c| c.1) != Some(cycle) {
                        self.fprintf("Cannot duplicate a point parameter!\n");
                        return false;
                    }
                } else {
                    self.fprintf("Cannot duplicate a parameter!\n");
                    return false;
                }
            }
        }
        let key: String = match key {
            Some(k) => k.to_string(),
            None => {
                let base = getnumericalpkey(mode);
                let mut k = base.to_string();
                let mut pidx = 0u32;
                while params.iter().any(|p| p.key == k) && pidx < 100_000 {
                    pidx += 1;
                    k = format!("{base}{pidx}");
                }
                k
            }
        };
        let mut el = el;
        el.passed.insert(0, EParam::new(&key));
        // The parameter receiving the element's value: a new object parameter, or a
        // new instance value of an existing one.
        enum Target {
            Obj,
            Inst,
            None,
        }
        let target = match params.iter().find(|p| p.key == key) {
            None => Target::Obj,
            Some(ops) => {
                if ops.which != mode {
                    self.fprintf(
                        "Error: Attempt to link a parameter to a parameter of a different type\n",
                    );
                    return false;
                } else if ops.value.type_code() == XC_EXPR {
                    Target::None
                } else {
                    let t = self.top;
                    let has = self
                        .instance(t)
                        .is_some_and(|i| i.params.iter().any(|p| p.key == key));
                    if has {
                        Target::None
                    } else {
                        Target::Inst
                    }
                }
            }
        };
        let mut value: Option<ParamValue> = None;
        if !matches!(target, Target::None) {
            let int = |v: i32| Some(ParamValue::Int(v));
            let flt = |v: f32| Some(ParamValue::Float(v));
            if mode == P_COLOR {
                value = int(el.color);
            }
            let loccycle = if cycle == -1 {
                ecycle.map(|c| c.1).unwrap_or(-1)
            } else {
                cycle
            };
            let setpt = |ep: &mut Vec<EParam>, d: EParamData| {
                if let Some(e) = ep.first_mut() {
                    e.pdata = d;
                }
            };
            let mut passed = std::mem::take(&mut el.passed);
            match &mut el.kind {
                Kind::Label(l) => match mode {
                    P_POSITION_X => value = int(l.position.x as i32),
                    P_POSITION_Y => value = int(l.position.y as i32),
                    P_ANCHOR => value = int(l.anchor as i32),
                    P_ROTATION => value = flt(l.rotation),
                    P_SCALE => value = flt(l.scale),
                    _ => {}
                },
                Kind::Arc(a) => match mode {
                    P_POSITION_X => value = int(a.position.x as i32),
                    P_POSITION_Y => value = int(a.position.y as i32),
                    P_ANGLE1 => value = flt(a.angle1),
                    P_ANGLE2 => value = flt(a.angle2),
                    P_RADIUS => value = int(a.radius as i32),
                    P_MINOR_AXIS => value = int(a.yaxis as i32),
                    P_STYLE => value = int(a.style as i32),
                    P_LINEWIDTH => value = flt(a.width),
                    _ => {}
                },
                Kind::Instance(x) => match mode {
                    P_POSITION_X => value = int(x.position.x as i32),
                    P_POSITION_Y => value = int(x.position.y as i32),
                    P_ROTATION => value = flt(x.rotation),
                    P_SCALE => value = flt(x.scale),
                    _ => {}
                },
                Kind::Polygon(p) => match mode {
                    P_POSITION_X | P_POSITION_Y => {
                        value = point_param(&mut p.points, loccycle, mode == P_POSITION_X);
                        setpt(&mut passed, EParamData::Point(loccycle));
                    }
                    P_STYLE => value = int(p.style as i32),
                    P_LINEWIDTH => value = flt(p.width),
                    _ => {}
                },
                Kind::Spline(s) => match mode {
                    P_POSITION_X | P_POSITION_Y => {
                        value = point_param(&mut s.ctrl, loccycle, mode == P_POSITION_X);
                        s.calc();
                        setpt(&mut passed, EParamData::Point(loccycle));
                    }
                    P_STYLE => value = int(s.style as i32),
                    P_LINEWIDTH => value = flt(s.width),
                    _ => {}
                },
                Kind::Path(path) => match mode {
                    P_POSITION_X | P_POSITION_Y => {
                        let x = mode == P_POSITION_X;
                        let sub = if cycle == -1 { ecycle } else { None };
                        match sub {
                            Some((k, c)) => {
                                value = match path.parts.get(k).map(|q| &q.kind) {
                                    Some(Kind::Polygon(pp)) => pp
                                        .points
                                        .get(c.max(0) as usize)
                                        .map(|q| if x { q.x } else { q.y }),
                                    Some(Kind::Spline(ss)) => ss
                                        .ctrl
                                        .get(c.max(0) as usize)
                                        .map(|q| if x { q.x } else { q.y }),
                                    _ => None,
                                }
                                .and_then(|v| int(v as i32));
                                setpt(&mut passed, EParamData::PathPt(k as i16, c as i16));
                            }
                            None => {
                                // the whole path, relative to its first point
                                let first = match path.parts.first().map(|q| &q.kind) {
                                    Some(Kind::Polygon(pp)) => pp.points.first().copied(),
                                    Some(Kind::Spline(ss)) => Some(ss.ctrl[0]),
                                    _ => None,
                                };
                                if let Some(f) = first {
                                    let v = if x { f.x } else { f.y };
                                    value = int(v as i32);
                                    for q in &mut path.parts {
                                        match &mut q.kind {
                                            Kind::Polygon(pp) => shift(&mut pp.points, v, x),
                                            Kind::Spline(ss) => {
                                                shift(&mut ss.ctrl, v, x);
                                                ss.calc();
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                setpt(&mut passed, EParamData::Point(-1));
                            }
                        }
                    }
                    P_STYLE => value = int(path.style as i32),
                    P_LINEWIDTH => value = flt(path.width),
                    _ => {}
                },
                _ => {}
            }
            el.passed = passed;
        }
        match target {
            Target::Obj => {
                let v = value.unwrap_or(ParamValue::Int(0));
                if let Some(o) = self.doc.obj_mut(obj) {
                    o.params.insert(
                        0,
                        OParam {
                            key: key.clone(),
                            which: mode,
                            value: v,
                        },
                    );
                }
                self.incr_changes(obj);
            }
            Target::Inst => {
                let t = self.top;
                if let Some(mut inst) = self.instance(t) {
                    let v = value.unwrap_or(ParamValue::Int(0));
                    inst.params.insert(
                        0,
                        OParam {
                            key: key.clone(),
                            which: mode,
                            value: v,
                        },
                    );
                    self.set_top_instance_params(inst.params);
                }
            }
            Target::None => {}
        }
        if let Some(slot) = self.top_part_mut(idx) {
            *slot = el;
        }
        true
    }

    /// `makeparam(label, key)`: make the selected text of label `idx` (`textend` to
    /// `textpos`), or all of its text, the string parameter `key` of the current object.
    // Ported from xcircuit src/parameter.c (makeparam, paramcross)
    pub fn makeparam(
        &mut self,
        idx: usize,
        key: &str,
        ev: &mut dyn rxc_model::params::ExprEval,
    ) -> bool {
        let Some(obj) = self.top_obj() else {
            return false;
        };
        if self
            .doc
            .obj(obj)
            .is_some_and(|o| o.params.iter().any(|p| p.key == key))
        {
            self.wprintf(format!("There is already a parameter named {key}!"));
            self.textend = 0;
            return false;
        }
        let saved = std::mem::replace(&mut self.sel, vec![idx]);
        let es = self.edit_string();
        self.sel = saved;
        let Some(mut es) = es else { return false };
        let (tp, te) = (self.textpos as i32, self.textend as i32);
        let partial = te > 0 && te < tp;
        // paramcross: the cursor is not inside a parameter, and no parameter is in the
        // range (from the start for the whole string)
        let slots = es.slots(ev);
        let in_param = |k: Option<(usize, i32)>| {
            k.and_then(|(i, _)| slots.get(i))
                .is_some_and(|(l, _)| !matches!(l, crate::text::PartLoc::Label(_)))
        };
        let from = if partial {
            crate::text::slot_find(&slots, te).map(|x| x.0).unwrap_or(0)
        } else {
            0
        };
        let to = crate::text::slot_find(&slots, tp)
            .map(|x| x.0)
            .unwrap_or(slots.len());
        let nested = (partial && in_param(crate::text::slot_find(&slots, tp)))
            || slots
                .iter()
                .take(if partial { to } else { slots.len() })
                .skip(from)
                .any(|(l, p)| {
                    !matches!(l, crate::text::PartLoc::Label(_))
                        || matches!(p, StringPart::ParamStart(_))
                });
        if nested {
            self.wprintf("Parameters cannot be nested!");
            self.textend = 0;
            return false;
        }
        let l = &mut es.label;
        let (beg, end) = if partial {
            for pos in [te, tp] {
                if let Some((k, lp)) = crate::text::findstringpart(&l.string, pos) {
                    if lp > 0 {
                        if let Some(StringPart::Text(t)) = l.string.get_mut(k) {
                            let rest = t.split_off((lp as usize).min(t.len()));
                            l.string.insert(k + 1, StringPart::Text(rest));
                        }
                    }
                }
            }
            let b = crate::text::findstringpart(&l.string, te)
                .map(|x| x.0)
                .unwrap_or(l.string.len());
            let e = crate::text::findstringpart(&l.string, tp)
                .map(|x| x.0)
                .unwrap_or(l.string.len());
            (b, e.max(b))
        } else if matches!(l.string.first(), Some(StringPart::Font(_))) && l.string.len() > 1 {
            (1, l.string.len())
        } else {
            (0, l.string.len())
        };
        let mut value: Vec<StringPart> = l
            .string
            .splice(beg..end, [StringPart::ParamStart(key.to_string())])
            .collect();
        value.push(StringPart::ParamEnd);
        let label = es.label;
        if let Some(Kind::Label(dst)) = self.top_part_mut(idx).map(|e| &mut e.kind) {
            *dst = label;
        }
        if let Some(o) = self.doc.obj_mut(obj) {
            o.params.insert(
                0,
                OParam {
                    key: key.to_string(),
                    which: P_SUBSTRING,
                    value: ParamValue::String(value),
                },
            );
        }
        self.textend = 0;
        self.incr_changes(obj);
        true
    }

    /// `stringparam(key)`: in the text modes, make the selected text of the edited
    /// label a parameter; otherwise the selected label's text.
    // Ported from xcircuit src/menucalls.c (stringparam)
    pub fn stringparam(&mut self, key: &str, ev: &mut dyn rxc_model::params::ExprEval) -> bool {
        if self.eventmode == crate::TEXT_MODE || self.eventmode == crate::ETEXT_MODE {
            let Some(i) = self.sel.first().copied() else {
                return false;
            };
            let r = self.makeparam(i, key, ev);
            if self.eventmode == crate::ETEXT_MODE {
                self.unselect_all();
            } else {
                self.textpos += 2;
            }
            r
        } else if self.checkselect(LABEL, ev) {
            self.parameterize(P_SUBSTRING, Some(key), -1, ev)
        } else {
            false
        }
    }

    /// `parameterize(mode, key, cycle)`: make property `mode` of the selected elements
    /// (or of the element at the pointer) a parameter. The caller records the undo step.
    // Ported from xcircuit src/parameter.c (parameterize)
    pub fn parameterize(
        &mut self,
        mode: u8,
        key: Option<&str>,
        cycle: i32,
        ev: &mut dyn rxc_model::params::ExprEval,
    ) -> bool {
        let pre = !self.sel.is_empty();
        let ptype = PARAM_SELECT
            .get(mode as usize)
            .copied()
            .unwrap_or(crate::ALL_TYPES);
        if !self.checkselect(ptype, ev) {
            self.select_at_cursor(ptype, ev);
        }
        if !self.checkselect(ptype, ev) {
            return false;
        }
        let mut any = false;
        for i in self.sel.clone() {
            // (the C code also parameterizes selected elements of other types, giving
            // them a parameter that does nothing)
            if self.top_part(i).is_none_or(|e| e.type_code() & ptype == 0) {
                continue;
            }
            let ok = if mode == P_SUBSTRING {
                if self.sel.len() == 1 {
                    self.makeparam(i, key.unwrap_or("substring"), ev)
                } else {
                    false
                }
            } else if mode == P_POSITION {
                let a = self.makenumericalp(i, P_POSITION_X, key, cycle);
                let b = self.makenumericalp(i, P_POSITION_Y, key, cycle);
                a || b
            } else {
                self.makenumericalp(i, mode, key, cycle)
            };
            any |= ok;
        }
        if !pre {
            self.unselect_all();
        }
        any
    }
}

/// The parameter value of point `cycle` (x or y), or with `cycle` -1 of the first
/// point, making all points relative to it.
fn point_param(points: &mut [Point], cycle: i32, x: bool) -> Option<ParamValue> {
    let get = |p: &Point| if x { p.x } else { p.y };
    if cycle < 0 {
        let v = get(points.first()?);
        shift(points, v, x);
        Some(ParamValue::Int(v as i32))
    } else {
        points
            .get(cycle as usize)
            .map(|p| ParamValue::Int(get(p) as i32))
    }
}

fn shift(points: &mut [Point], v: i16, x: bool) {
    for p in points {
        if x {
            p.x = p.x.wrapping_sub(v);
        } else {
            p.y = p.y.wrapping_sub(v);
        }
    }
}

fn rxc_model_quote(s: &str) -> String {
    if s.is_empty() || s.contains(char::is_whitespace) {
        format!("{{{s}}}")
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::*;
    use rxc_model::params::NoEval;
    use rxc_model::*;

    #[test]
    fn instance_parameters() {
        let mut e = engine();
        let (_, src) = e.name_to_object("analoglib3::Resistor").unwrap();
        let el = e.new_instance(&src, Point::new(900, 800));
        let h = e.add_to_top(el, &mut NoEval).unwrap();
        let v = ParamValue::String(vec![StringPart::Text(b"33".to_vec()), StringPart::ParamEnd]);
        e.set_instance_param(h, "value", v.clone()).unwrap();
        let o = e.top_obj().unwrap();
        let i = e.index_of(o, h).unwrap();
        let inst = e.doc.obj(o).unwrap().parts[i]
            .as_instance()
            .unwrap()
            .clone();
        assert_eq!(
            inst.params.iter().find(|p| p.key == "value").unwrap().value,
            v
        );
        assert!(e.set_instance_param(h, "nosuch", v).is_err());
    }

    #[test]
    fn object_parameters() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        e.make_object_param(o, "w", P_NUMERIC, ParamValue::Float(2.0))
            .unwrap();
        assert!(e
            .make_object_param(o, "w", P_NUMERIC, ParamValue::Float(2.0))
            .is_err());
        e.delete_object_param(o, "w").unwrap();
        assert!(e.delete_object_param(o, "w").is_err());
    }
}
