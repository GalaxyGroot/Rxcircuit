// SPDX-License-Identifier: MIT
//! Component numbers: `netlist autonumber`, `renumber` and `checknumbers`.

use crate::{EResult, Engine};
use rxc_model::params::ExprEval;
use rxc_netlist::numbers::{duplicates, plan, Part};
use rxc_netlist::state::InstRef as NInst;

/// How the parts are numbered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumberReport {
    /// All numbered parts.
    pub total: usize,
    /// The parts still at "?", as "M? at (x, y)", with their schematic if it is not the
    /// current one.
    pub missing: Vec<String>,
    /// The names that several parts have.
    pub same: Vec<String>,
}

impl NumberReport {
    pub fn is_good(&self) -> bool {
        self.missing.is_empty() && self.same.is_empty()
    }
}

impl std::fmt::Display for NumberReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.total == 0 {
            return write!(f, "This drawing has no parts with a number.");
        }
        if self.is_good() {
            return write!(f, "All {} parts have their own number.", self.total);
        }
        let mut lines = Vec::new();
        if !self.missing.is_empty() {
            let n = self.missing.len();
            lines.push(format!("Without a number: {n} of {} parts", self.total));
            lines.extend(self.missing.iter().map(|m| format!("  {m}")));
        }
        if !self.same.is_empty() {
            lines.push("The same number more than once:".into());
            lines.extend(self.same.iter().map(|m| format!("  {m}")));
        }
        write!(f, "{}", lines.join("\n"))
    }
}

impl Engine {
    fn parts(&mut self, ev: &mut dyn ExprEval) -> EResult<Vec<Part>> {
        self.netlist_prepare(true, ev)?;
        let top = self.top_obj().ok_or("No netlist.")?;
        let t = self.top;
        let ti = self.net_inst(t).ok_or("No netlist.")?;
        Ok(self.with_netlister(ev, |n, doc, ev| n.parts(doc, ev, top, ti)))
    }

    /// What numbering would change: old name, new name. With `all` every part gets a new
    /// number from top to bottom, then left to right; else only those without one.
    pub fn number_plan(
        &mut self,
        all: bool,
        ev: &mut dyn ExprEval,
    ) -> EResult<Vec<(String, String)>> {
        let parts = self.parts(ev)?;
        Ok(changes(&parts, &plan(&parts, all)))
    }

    /// Number the parts; the changes made (see [`Engine::number_plan`]).
    pub fn number_parts(
        &mut self,
        all: bool,
        ev: &mut dyn ExprEval,
    ) -> EResult<Vec<(String, String)>> {
        let parts = self.parts(ev)?;
        let plan = plan(&parts, all);
        if !plan.is_empty() {
            self.with_netlister(ev, |n, doc, ev| n.set_numbers(doc, ev, &parts, &plan));
            // it holds the old numbers
            self.netlister = None;
            self.calcbbox_top(ev);
        }
        Ok(changes(&parts, &plan))
    }

    /// Find parts without a number and numbers used twice, and select those that are in
    /// the current drawing.
    pub fn check_numbers(&mut self, ev: &mut dyn ExprEval) -> EResult<NumberReport> {
        let parts = self.parts(ev)?;
        let top = self.top_obj();
        let place = |p: &Part| {
            let at = format!("{} at ({}, {})", p.name(), p.at.x, p.at.y);
            if Some(p.object) == top {
                at
            } else {
                format!("{at} in {}", self.doc.name(p.object))
            }
        };
        let same = duplicates(&parts);
        let report = NumberReport {
            total: parts.len(),
            missing: parts
                .iter()
                .filter(|p| p.number.is_none())
                .map(place)
                .collect(),
            same: same
                .iter()
                .filter_map(|&i| parts.get(i))
                .map(place)
                .collect(),
        };
        self.sel = parts
            .iter()
            .enumerate()
            .filter(|(i, p)| p.number.is_none() || same.contains(i))
            .filter_map(|(_, p)| match p.inst {
                NInst::Part(o, i) if Some(o) == top => Some(i),
                _ => None,
            })
            .collect();
        Ok(report)
    }
}

fn changes(parts: &[Part], plan: &[(usize, String)]) -> Vec<(String, String)> {
    plan.iter()
        .filter_map(|(i, n)| {
            let p = parts.get(*i)?;
            Some((p.name(), format!("{}{n}", p.device)))
        })
        .collect()
}
