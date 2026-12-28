// SPDX-License-Identifier: MIT
//! Netlist > Component Numbers > Renumber Components: shows the names that change and asks.

use crate::core::Core;
use crate::dialogs::Outcome;
use eframe::egui;
use rxc_script::{InterpEval, Script};

impl Core {
    /// The names `renumber` changes in the current drawing: old, new.
    pub fn number_changes(&mut self) -> Result<Vec<(String, String)>, String> {
        let Script { interp, engine, .. } = &mut self.script;
        let mut e = engine.try_borrow_mut().map_err(|_| "busy".to_string())?;
        e.number_plan(true, &mut InterpEval(interp))
    }
}

pub(crate) fn show(ui: &mut egui::Ui, changes: &[(String, String)]) -> Outcome {
    let mut out = Outcome::Keep;
    if changes.is_empty() {
        ui.label("The components are numbered in order already.");
        ui.add_space(8.0);
        if ui.button("Close").clicked() {
            out = Outcome::Close;
        }
        return out;
    }
    let n = changes.len();
    let s = if n == 1 { "" } else { "s" };
    ui.strong(format!("{n} component{s} will get a new name:"));
    egui::ScrollArea::vertical()
        .max_height((ui.available_height() - 90.0).max(60.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (old, new) in changes {
                    ui.label(format!("{old} -> {new}"));
                    ui.add_space(12.0);
                }
            });
        });
    ui.separator();
    ui.label(
        "The netlist uses these names: a layout or a test circuit made with the old ones \
         has to follow. Undo brings the old numbers back.",
    );
    ui.horizontal(|ui| {
        if ui.button("Renumber").clicked() {
            out = Outcome::Run("renumber".into());
        }
        if ui.button("Cancel").clicked() {
            out = Outcome::Close;
        }
    });
    out
}
