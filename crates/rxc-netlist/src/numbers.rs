// SPDX-License-Identifier: MIT
//! Component numbers ("M1", "R2"): numbering in reading order (XCircuit's auto-number
//! takes the order in which the parts were drawn), renumbering and checking.
//!
//! A numbered component has a string parameter "index" (or "idx") whose default is "?";
//! the number is the instance's value of it.

use crate::connect::DEPTH_LIMIT;
use crate::state::*;
use crate::strings::textcomp;
use rxc_model::params::ExprEval;
use rxc_model::*;
use std::collections::HashSet;

/// One component that has a number, or should have one.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The schematic it is in.
    pub object: ObjId,
    pub inst: InstRef,
    /// The letter before the number ("M").
    pub device: String,
    /// `None`: still "?".
    pub number: Option<String>,
    pub at: Point,
    key: &'static str,
}

impl Part {
    pub fn name(&self) -> String {
        format!("{}{}", self.device, self.number.as_deref().unwrap_or("?"))
    }

    /// What must be unique in a netlist: the schematic and the name (SPICE takes "m1" for
    /// "M1").
    fn group(&self) -> (ObjId, String) {
        (self.object, self.device.to_uppercase())
    }

    fn count(&self) -> Option<u32> {
        let n = self.number.as_ref()?;
        let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| n.parse().ok()).flatten()
    }
}

/// The new number of each part of `parts` that gets one: index into `parts`, number.
/// `parts` is in reading order. With `all`, every part is numbered again from 1, except
/// those whose "number" is a name the user chose (it is not digits only); else only the
/// parts without a number get one, the lowest that is free.
pub fn plan(parts: &[Part], all: bool) -> Vec<(usize, String)> {
    let mut used: HashSet<((ObjId, String), u32)> = parts
        .iter()
        .filter(|_| !all)
        .filter_map(|p| Some((p.group(), p.count()?)))
        .collect();
    let mut next = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        if p.number.is_some() && !(all && p.count().is_some()) {
            continue;
        }
        let n = next.entry(p.group()).or_insert(1u32);
        while !used.insert((p.group(), *n)) {
            *n = n.saturating_add(1);
        }
        let text = n.to_string();
        if p.number.as_ref() != Some(&text) {
            out.push((i, text));
        }
    }
    out
}

/// The parts of `parts` whose name another part of the same schematic has too.
pub fn duplicates(parts: &[Part]) -> Vec<usize> {
    let mut count = std::collections::HashMap::new();
    let name = |p: &Part| (p.object, p.name().to_uppercase());
    for p in parts.iter().filter(|p| p.number.is_some()) {
        *count.entry(name(p)).or_insert(0usize) += 1;
    }
    parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.number.is_some() && count.get(&name(p)).is_some_and(|&n| n > 1))
        .map(|(i, _)| i)
        .collect()
}

impl Netlister {
    /// The numbered components of `obj` (instance `inst`) and of the schematics below it,
    /// each schematic's from top to bottom, then left to right.
    pub fn parts(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        obj: ObjId,
        inst: InstRef,
    ) -> Vec<Part> {
        let mut cx = self.cx(doc, ev);
        if !cx.checkvalid(obj, 0) {
            cx.destroynets(obj);
            cx.createnets(inst, false);
        }
        cx.cleartraversed(obj);
        cx.resolve_devnames(obj, 0);
        let mut out = Vec::new();
        let mut seen = HashSet::from([obj]);
        cx.parts_of(obj, 0, &mut seen, &mut out);
        out
    }

    /// Give parts their new numbers (see [`plan`]).
    pub fn set_numbers(
        &mut self,
        doc: &mut Doc,
        ev: &mut dyn ExprEval,
        parts: &[Part],
        plan: &[(usize, String)],
    ) {
        let mut cx = self.cx(doc, ev);
        for (i, text) in plan {
            if let Some(p) = parts.get(*i) {
                cx.set_index(p.inst, p.key, text);
            }
        }
    }
}

impl Cx<'_> {
    fn parts_of(
        &mut self,
        cschem: ObjId,
        depth: usize,
        seen: &mut HashSet<ObjId>,
        out: &mut Vec<Part>,
    ) {
        if depth > DEPTH_LIMIT {
            return;
        }
        let mut here: Vec<Part> = Vec::new();
        let mut below = Vec::new();
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if seen.insert(call.callobj) {
                below.push(call.callobj);
            }
            // a bus makes several calls through one instance
            if here.iter().any(|p| p.inst == call.callinst) {
                continue;
            }
            let Some(inst) = self.inst(call.callinst).cloned() else {
                continue;
            };
            let found = ["index", "idx"].into_iter().find_map(|k| {
                let p = self.doc.obj(inst.thisobject)?.param(k)?;
                Some((k, p.value.clone()))
            });
            let Some((key, ParamValue::String(default))) = found else {
                continue;
            };
            if !textcomp(&self.resolve(&default, None), b"?") {
                continue;
            }
            let own = inst.params.iter().find(|p| p.key == key).map(|p| &p.value);
            let number = match own {
                Some(ParamValue::String(v)) => {
                    let t = String::from_utf8_lossy(&self.textprint(v, None)).into_owned();
                    let t = t.trim();
                    (!matches!(t, "" | "?")).then(|| t.to_string())
                }
                Some(ParamValue::Int(n)) => Some(n.to_string()),
                Some(ParamValue::Float(n)) => Some(n.to_string()),
                Some(ParamValue::Expr(e)) => Some(format!("[{e}]")),
                None => None,
            };
            here.push(Part {
                object: cschem,
                inst: call.callinst,
                device: String::from_utf8_lossy(&self.call_devname(&call)).into_owned(),
                number,
                at: inst.position,
                key,
            });
        }
        here.sort_by_key(|p| (std::cmp::Reverse(p.at.y), p.at.x));
        out.append(&mut here);
        for o in below {
            self.parts_of(o, depth + 1, seen, out);
        }
    }

    /// The instance's own value of parameter `key`, a text.
    fn set_index(&mut self, inst: InstRef, key: &str, text: &str) {
        let Some(mut p) = self
            .inst_obj(inst)
            .and_then(|o| self.doc.obj(o))
            .and_then(|o| o.param(key))
            .cloned()
        else {
            return;
        };
        // the default's text with the number in place of "?": it has an end mark too
        let ParamValue::String(v) = &mut p.value else {
            return;
        };
        let text = text.as_bytes().to_vec();
        match v.iter_mut().find(|s| matches!(s, StringPart::Text(_))) {
            Some(StringPart::Text(t)) => *t = text,
            _ => v.insert(0, StringPart::Text(text)),
        }
        if let Some(i) = self.inst_mut(inst) {
            match i.params.iter_mut().find(|x| x.key == key) {
                Some(x) => *x = p,
                None => i.params.insert(0, p),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(names: &[(&str, Option<&str>)]) -> Vec<Part> {
        let part = |(i, (d, n)): (usize, &(&str, Option<&str>))| Part {
            object: ObjId(0),
            inst: InstRef::Part(ObjId(0), i),
            device: d.to_string(),
            number: n.map(str::to_string),
            at: Point::new(0, 0),
            key: "index",
        };
        names.iter().enumerate().map(part).collect()
    }

    fn after(names: &[(&str, Option<&str>)], all: bool) -> Vec<String> {
        let mut p = parts(names);
        for (i, n) in plan(&p, all) {
            p[i].number = Some(n);
        }
        assert!(plan(&p, all).is_empty(), "again changes nothing");
        p.iter().map(Part::name).collect()
    }

    #[test]
    fn numbers() {
        let p = [
            ("M", None),
            ("M", Some("1")),
            ("R", None),
            ("M", Some("3")),
            ("M", Some("bias")),
            ("m", None),
        ];
        assert_eq!(after(&p, false), ["M2", "M1", "R1", "M3", "Mbias", "m4"]);
        assert_eq!(after(&p, true), ["M1", "M2", "R1", "M3", "Mbias", "m4"]);
        assert!(plan(&[], true).is_empty());
        let big = [("M", Some("99999999999999999999")), ("M", None)];
        assert_eq!(after(&big, false), ["M99999999999999999999", "M1"]);
    }

    #[test]
    fn same_names() {
        let p = parts(&[
            ("M", Some("1")),
            ("R", Some("1")),
            ("m", Some("1")),
            ("M", None),
            ("M", None),
        ]);
        assert_eq!(duplicates(&p), [0, 2]);
    }
}
