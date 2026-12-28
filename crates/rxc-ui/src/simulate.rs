// SPDX-License-Identifier: MIT
//! The Simulate menu: runs of the `simulate` commands ([`rxc_script::sim`]) in the
//! background, with their output in the console, and the Simulator Settings window.

use crate::console::{self, LineKind};
use crate::core::Core;
use crate::dialogs::Outcome;
use crate::{keyfile, rcfile};
use eframe::egui;
use rxc_script::sim;
use std::time::Duration;

/// How often a running simulation is looked at.
const POLL: Duration = Duration::from_millis(100);

/// The Simulator Settings window.
#[derive(Clone, Debug, Default)]
pub struct SimulatorDlg {
    /// The path as typed; empty: rSVsim is looked for.
    pub path: String,
    /// The path `found` belongs to.
    seen: Option<String>,
    found: Option<Result<String, String>>,
    error: String,
}

impl Core {
    /// Type `cmd` into the console and run it there, so that the user sees the command.
    /// What the user was typing stays.
    pub fn run_in_console(&mut self, cmd: &str) {
        self.console.raise();
        let input = std::mem::replace(&mut self.console.input, cmd.to_string());
        console::submit(self);
        self.console.cursor = input.len();
        self.console.input = input;
    }

    /// Draw a tutorial circuit: its Tcl script runs in the console.
    pub fn tutorial(&mut self, name: &str) {
        let dirs = self
            .script
            .engine
            .try_borrow()
            .map(|e| e.env.lib_dirs.clone())
            .unwrap_or_default();
        let file = dirs
            .iter()
            .map(|d| d.join("tutorials").join(format!("{name}.tcl")))
            .find(|p| p.is_file());
        match file {
            Some(f) => {
                let f = f.to_string_lossy().replace('\\', "/");
                self.run_in_console(&format!("source {}", crate::core::tcl_quote(&f)));
            }
            None => self.status = format!("the tutorial {name}.tcl is not in the library folder"),
        }
    }

    /// Take what the simulation in the background printed and how it ended.
    pub fn poll_simulation(&mut self) {
        let news = self.script.sim.poll();
        if !news.text.is_empty() {
            self.console.output(&news.text);
        }
        match news.end {
            Some(Ok(())) => self.status = "rSVsim is done".into(),
            Some(Err(e)) => {
                // the reason must not go unseen
                self.console.push(LineKind::Error, &e);
                self.console.raise();
                self.status = e;
            }
            None => {}
        }
    }

    /// Stop the simulation in the background.
    pub fn stop_simulation(&mut self) {
        self.status = if self.script.sim.stop() {
            self.console.message("Simulation stopped.");
            "simulation stopped".into()
        } else {
            "no simulation is running".into()
        };
    }

    /// Write the simulator's path to the startup file (empty: look for rSVsim).
    pub fn set_simulator(&mut self, path: &str) -> Result<(), String> {
        let path = path.trim();
        if path.contains(['\n', '\r']) {
            return Err("the path must be one line".into());
        }
        let rc = self.rcfile.clone().ok_or("there is no startup file")?;
        let old = keyfile::read(&rc)?.unwrap_or_default();
        keyfile::write_atomic(&rc, &rcfile::with_simulator(&old, path))?;
        self.status = format!("saved in {}", rc.display());
        Ok(())
    }
}

/// Each frame: follow the simulation in the background.
pub(crate) fn run(ctx: &egui::Context, core: &mut Core) {
    core.poll_simulation();
    if core.script.sim.is_running() || core.script.sim.is_opening() {
        ctx.request_repaint_after(POLL);
    }
}

/// The settings as the startup file has them.
pub(crate) fn settings(core: &Core) -> SimulatorDlg {
    SimulatorDlg {
        path: core.script.sim.setting(),
        ..SimulatorDlg::default()
    }
}

/// The contents of the Simulator Settings window.
pub(crate) fn show(ui: &mut egui::Ui, core: &mut Core, d: &mut SimulatorDlg) -> Outcome {
    let mut out = Outcome::Keep;
    ui.label("Rxcircuit simulates with ngspice through rSVsim. Path of the rsvsim program:");
    ui.horizontal(|ui| {
        #[cfg(not(target_arch = "wasm32"))]
        if ui.button("Browse…").clicked() {
            if let Some(p) = rfd::FileDialog::new()
                .set_title("Select the rsvsim program")
                .pick_file()
            {
                d.path = p.display().to_string();
            }
        }
        ui.add(
            egui::TextEdit::singleline(&mut d.path)
                .hint_text("empty: found by itself")
                .desired_width(f32::INFINITY),
        );
    });
    if d.seen.as_ref() != Some(&d.path) {
        d.found = Some(sim::find(d.path.trim()).map(|p| p.display().to_string()));
        d.seen = Some(d.path.clone());
    }
    match &d.found {
        Some(Ok(p)) => ui.label(format!("Uses: {p}")),
        Some(Err(e)) => ui.colored_label(ui.visuals().error_fg_color, e),
        None => ui.label(""),
    };
    ui.separator();
    let rc = core
        .rcfile
        .as_ref()
        .map_or(sim::RC_FILE.to_string(), |p| p.display().to_string());
    ui.label(format!(
        "Save writes the line \"simulator <path>\" to {rc}, which is read at every run. \
         Without a path, the environment variable RSVSIM is used, then PATH."
    ));
    ui.add_space(4.0);
    ui.label(
        "Where ngspice itself is (its path, or a Docker image) is a setting of rSVsim: \
         see `rsvsim help config`.",
    );
    if !d.error.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &d.error);
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button("Save").clicked() {
            match core.set_simulator(&d.path) {
                Ok(()) => out = Outcome::Close,
                Err(e) => d.error = e,
            }
        }
        if ui.button("Cancel").clicked() {
            out = Outcome::Close;
        }
    });
    out
}
