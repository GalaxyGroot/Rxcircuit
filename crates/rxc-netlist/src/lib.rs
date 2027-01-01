// SPDX-License-Identifier: MIT
// Ported from xcircuit src/netlist.c (writenet), src/tclxcircuit.c (xctcl_netlist "write")
//! rxc-netlist (L3): connectivity and SPICE / sim / PCB netlists, matching the C
//! XCircuit's output byte for byte.
//!
//! [`Netlister`] holds what the C program keeps between commands (the netlist of every
//! object, temporary pins, device numbers); [`Netlister::write`] is
//! `netlist write <format> <extension> [-flat]` on a page. [`write_netlist`] is the
//! same with a fresh netlister.

pub mod connect;
pub mod highlight;
mod index;
pub mod numbers;
pub mod output;
pub mod query;
pub mod state;
pub mod strings;

pub use highlight::NetDraw;
pub use query::{NVal, NetElements};
pub use state::{GList, Netlister};

use rxc_model::params::ExprEval;
use rxc_model::*;
use state::{Cx, InstRef};

/// Netlist formats of `netlist write`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `netlist write spice spice`: hierarchical SPICE.
    Spice,
    /// `netlist write spice spiceflat -flat`
    SpiceFlat,
    /// `netlist write sim sim`: hierarchical (user-mode) sim.
    Sim,
    /// `netlist write sim simflat -flat`
    SimFlat,
    /// `netlist write pcb pcb`
    Pcb,
}

impl Format {
    /// The mode string `writenet` receives.
    pub fn mode(self) -> &'static str {
        match self {
            Format::Spice => "spice",
            Format::SpiceFlat => "flatspice",
            Format::Sim => "sim",
            Format::SimFlat => "flatsim",
            Format::Pcb => "pcb",
        }
    }

    /// The file extension the reference run uses.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Spice => "spice",
            Format::SpiceFlat => "spiceflat",
            Format::Sim => "sim",
            Format::SimFlat => "simflat",
            Format::Pcb => "pcb",
        }
    }

    pub const ALL: [Format; 5] = [
        Format::Spice,
        Format::SpiceFlat,
        Format::Sim,
        Format::SimFlat,
        Format::Pcb,
    ];
}

/// Netlist of page `page` with a fresh netlister. Returns (file name, bytes) or the C
/// error message. Sets `doc.page`.
pub fn write_netlist(
    doc: &mut Doc,
    eval: &mut dyn ExprEval,
    page: usize,
    fmt: Format,
) -> Result<(String, Vec<u8>), String> {
    Netlister::new().write(doc, eval, page, fmt)
}

impl Netlister {
    /// `netlist write <format> <extension> [-flat]` with page `page` current. Returns
    /// (file name `<schematic>.<extension>`, file bytes) or the error message of the
    /// Tcl command. Sets `doc.page`.
    pub fn write(
        &mut self,
        doc: &mut Doc,
        eval: &mut dyn ExprEval,
        page: usize,
        fmt: Format,
    ) -> Result<(String, Vec<u8>), String> {
        self.write_mode(doc, eval, page, fmt.mode(), fmt.extension())
    }

    /// As [`Netlister::write`] with an explicit mode (`spice`, `flatspice`, `flatsim`,
    /// `pcb`, or a user-defined mode) and extension.
    pub fn write_mode(
        &mut self,
        doc: &mut Doc,
        eval: &mut dyn ExprEval,
        page: usize,
        mode: &str,
        ext: &str,
    ) -> Result<(String, Vec<u8>), String> {
        self.write_mode_end(doc, eval, page, mode, ext, true)
    }

    /// As [`Netlister::write_mode`]; `spice_end` is the `[spice_end]` argument of
    /// `netlist write` (write the final ".end" line of SPICE netlists).
    pub fn write_mode_end(
        &mut self,
        doc: &mut Doc,
        eval: &mut dyn ExprEval,
        page: usize,
        mode: &str,
        ext: &str,
        spice_end: bool,
    ) -> Result<(String, Vec<u8>), String> {
        if page >= doc.pages.len()
            || doc
                .pages
                .get(page)
                .and_then(|p| p.pageinst.as_ref())
                .is_none()
        {
            return Err("No netlist.".into());
        }
        doc.page = page;
        let mut cx = self.cx(doc, eval);
        // xctcl_netlist: make sure a valid netlist exists for the current page.
        let tinst = InstRef::Page(page);
        match cx.updatenets(tinst, false) {
            r if r < 0 => return Err("Check circuit for infinite recursion.".into()),
            0 => return Err("No netlist.".into()),
            _ => {}
        }
        cx.n.spice_end = spice_end;
        let top = cx
            .inst_obj(tinst)
            .ok_or_else(|| "No netlist.".to_string())?;
        cx.writenet(top, mode.as_bytes(), ext)
    }
}

impl Cx<'_> {
    /// `writenet`
    fn writenet(
        &mut self,
        thisobject: ObjId,
        mode: &[u8],
        suffix: &str,
    ) -> Result<(String, Vec<u8>), String> {
        let mut cschem = if self.schemtype(thisobject) == SECONDARY {
            self.symschem(thisobject).unwrap_or(thisobject)
        } else {
            thisobject
        };
        let cname = self.name(cschem);
        let thisinst = (0..self.doc.pages.len())
            .find(|&i| {
                self.page_inst(i)
                    .and_then(|r| self.inst_obj(r))
                    .is_some_and(|o| self.name(o) == cname)
            })
            .map(InstRef::Page);
        let Some(thisinst) = thisinst else {
            self.msg("Not a schematic. . . cannot generate output!");
            return Err("Not a schematic. . . cannot generate output!".into());
        };
        if self.updatenets(thisinst, false) <= 0 {
            self.msg("No file written!");
            return Err("No file written!".into());
        }
        let base = match cname.find(':') {
            Some(k) => cname.get(..k).unwrap_or("").to_string(),
            None => cname.clone(),
        };
        let filename = format!("{base}.{suffix}");
        let mut out: Vec<u8> = Vec::new();

        // from here on labels are looked up by net for every pin written
        self.found.names = Some(Default::default());
        self.cleartraversed(cschem);
        self.clear_indices(cschem, 0);
        self.n.included.clear();

        let sp_end_save = self.n.spice_end;
        let mut is_spice = false;
        let ver = format!("XCircuit v{PROG_VERSION} rev {PROG_REVISION}");
        let symschem_of_top = |cx: &Self, c: ObjId| -> ObjId {
            if cx.schemtype(thisobject) == SYMBOL {
                cx.symschem(thisobject).unwrap_or(c)
            } else {
                c
            }
        };
        match mode {
            b"spice" => {
                cschem = symschem_of_top(self, cschem);
                is_spice = true;
                let sub = if self.schemtype(thisobject) == SYMBOL {
                    "sub"
                } else {
                    ""
                };
                let n = self.name(cschem);
                out.extend_from_slice(
                    format!("*SPICE {sub}circuit <{n}> from {ver}\n\n").as_bytes(),
                );
                self.cleartraversed(cschem);
                self.writehierarchy(cschem, thisinst, None, &mut out, mode, 0);
            }
            b"flatspice" => {
                is_spice = true;
                out.extend_from_slice(
                    format!("*SPICE (flattened) circuit \"{cname}\" from {ver}\n\n").as_bytes(),
                );
                self.topflat(cschem, thisinst, b"", &mut out, mode);
            }
            b"pseuspice" => {
                is_spice = true;
                out.extend_from_slice(
                    format!("*SPICE subcircuit \"{cname}\" from {ver}\n\n").as_bytes(),
                );
                self.writeflat(cschem, b"", &mut out, mode, 0);
                self.n.flatrecord.clear();
            }
            b"flatsim" | b"pseusim" => {
                out.extend_from_slice(format!("| sim circuit \"{cname}\" from {ver}\n").as_bytes());
                self.topflat(cschem, thisinst, b"", &mut out, mode);
            }
            b"pcb" => {
                let mut pt = output::PTable::default();
                self.writepcb(&mut pt, cschem, b"", mode, 0);
                self.outputpcb(&pt, &mut out);
            }
            m if m.starts_with(b"flat") => {
                cschem = symschem_of_top(self, cschem);
                self.cleartraversed(cschem);
                self.writeflat(cschem, b"", &mut out, mode, 0);
                self.n.flatrecord.clear();
            }
            m if m.starts_with(b"pseu") => {
                cschem = symschem_of_top(self, cschem);
                self.cleartraversed(cschem);
                self.topflat(cschem, thisinst, b"", &mut out, mode);
            }
            _ => {
                cschem = symschem_of_top(self, cschem);
                self.cleartraversed(cschem);
                self.writehierarchy(cschem, thisinst, None, &mut out, mode, 0);
            }
        }
        if is_spice && self.n.spice_end {
            out.extend_from_slice(b".end\n");
        }
        self.n.spice_end = sp_end_save;
        let m = String::from_utf8_lossy(mode).into_owned();
        self.msg(format!("{m} netlist saved as {filename}"));
        Ok((filename, out))
    }
}
