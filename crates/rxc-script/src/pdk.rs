// SPDX-License-Identifier: MIT
//! `loadpdk`: the schematic symbols of a PDK (sky130), which write netlist lines with the
//! names of its devices. They come with the PDK, in `libs.tech/xcircuit`.

use crate::args::wrong_args;
use crate::{err, with_ev, Cx, Res};
use std::path::{Path, PathBuf};

/// The command: name, usage, description.
pub const PDK_COMMANDS: [(&str, &str, &str); 1] = [(
    "loadpdk",
    "loadpdk ?folder?",
    "Load the schematic symbols of a PDK such as sky130: its transistors, resistors, \
     capacitors and gates, which write the PDK's device names into the SPICE netlist. The \
     folder is the one with the PDKs, such as D:/pdks; without it, the variable PDK_ROOT is \
     used. To have them at every start, put the line in .rxcircuitrc.",
)];

/// Where a PDK keeps its symbols.
const SYMBOLS: &str = "libs.tech/xcircuit";

/// `~` as the home folder.
fn expand(given: &str) -> PathBuf {
    let rest = given
        .strip_prefix("~/")
        .or_else(|| given.strip_prefix("~\\"));
    #[cfg(not(target_arch = "wasm32"))]
    let home = crate::sim::home();
    #[cfg(target_arch = "wasm32")]
    let home: Option<PathBuf> = None;
    match (rest, home) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(given),
    }
}

/// The library files (`.lps`) of a folder, in the order of their names.
fn libraries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "lps") && p.is_file())
        .collect();
    out.sort();
    out
}

/// The symbol libraries a path means: a folder of them or one of its files, a PDK, or the
/// folder the PDKs are in. There, `pdk` (the variable PDK) goes first, then their names.
fn find(given: &Path, pdk: &str) -> Vec<PathBuf> {
    let dir = match given.parent() {
        Some(d) if given.is_file() => d,
        _ => given,
    };
    let mut pdks = Vec::new();
    if !pdk.is_empty() {
        pdks.push(dir.join(pdk));
    }
    let mut others: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .collect();
    others.sort();
    pdks.extend(others);
    // a folder of symbols is taken only if it is one: any folder can hold an .lps file
    let own = libraries(dir);
    if !own.is_empty() && (given.is_file() || dir.ends_with("xcircuit")) {
        return own;
    }
    std::iter::once(dir.to_path_buf())
        .chain(pdks)
        .map(|d| libraries(&d.join(SYMBOLS)))
        .find(|l| !l.is_empty())
        .unwrap_or_default()
}

/// Whether `loadpdk` finds symbols in this folder, or takes this file.
pub fn has_symbols(given: &Path) -> bool {
    !find(given, &variable("PDK")).is_empty()
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_default().trim().to_string()
}

/// Whether `loadpdk` finds symbols without a folder.
pub fn is_known() -> bool {
    let root = variable("PDK_ROOT");
    !root.is_empty() && !find(&expand(&root), &variable("PDK")).is_empty()
}

pub(crate) fn loadpdk(cx: &mut Cx, objv: &[String]) -> Res {
    let given = match objv {
        [_] => variable("PDK_ROOT"),
        [_, f] => f.trim().to_string(),
        _ => return err(wrong_args(objv, 1, "?folder?")),
    };
    if given.is_empty() {
        return err(
            "Say where the PDKs are, for example: loadpdk D:/pdks (or set the variable PDK_ROOT)",
        );
    }
    let files = find(&expand(&given), &variable("PDK"));
    if files.is_empty() {
        return err(format!(
            "There are no PDK symbols in {given}: they are in <PDK>/{SYMBOLS}, such as \
             sky130A/{SYMBOLS}"
        ));
    }
    let mut text = Vec::new();
    for f in &files {
        let name = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if cx.e.doc.libs.iter().any(|l| l.name == name) {
            text.push(format!("{name}: loaded already"));
            continue;
        }
        let lib = cx.e.create_library(Some(&name));
        let mut path = f.to_string_lossy().into_owned();
        if cfg!(windows) {
            path = path.replace('\\', "/");
        }
        if !with_ev!(cx, |e, ev| e.load_library(lib, &path, ev)) {
            return err(format!("{path} can't be loaded"));
        }
        cx.e.rename_library(lib, &name);
        let n = cx.e.doc.libs.get(lib).map_or(0, |l| l.objects.len());
        text.push(format!("{name}: {n} symbols"));
    }
    text.push("They are in File > Library Manager.".into());
    cx.done(objv, Some(text.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Script;
    use rxc_engine::Env;

    /// A library with one transistor that writes a sky130 line, as the PDK's do.
    const LPS: &str = "%! PostScript set of library objects for XCircuit\n\
        %  Version: 3.10\n%  Library name is: sky130_fd_pr\n%\n\n\
        % XCircuitLib library objects\n\
        /sky130_fd_pr::nMOS {\n\
        <</@index (?) /@length (0.15) /@width (1) /@class (X) >> begingate\n\
        1 1.000 0 -64 0 64 2 polygon\n\
        (D) {/Times-Roman cf} 2 9 0.000 1.000 0 64 pinlabel\n\
        (S) {/Times-Roman cf} 2 13 0.000 1.000 0 -64 pinlabel\n\
        mark @length ( l=) @width ( w=) ( %pD %pS sky130_fd_pr__nfet_01v8) @index @class \
        (spice:) {/Times-Roman cf} ctmk 4 0.000 1.000 -244 -139 infolabel\n\
        endgate\n} def\n\n% EndLib\n";

    #[test]
    fn symbols_are_found_from_the_folder_of_the_pdks() {
        let root = std::env::temp_dir().join(format!("rxc pdk {}", std::process::id()));
        let dir = root.join("sky130A").join(SYMBOLS);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(root.join("ihp-sg13g2/libs.tech")).unwrap();
        let file = dir.join("sky130_fd_pr.lps");
        std::fs::write(&file, LPS).unwrap();
        std::fs::write(root.join("notes.lps"), "no library").unwrap();
        for given in [&root, &root.join("sky130A"), &dir, &file] {
            assert_eq!(find(given, ""), std::slice::from_ref(&file), "{given:?}");
        }
        assert_eq!(find(&root, "nosuch"), std::slice::from_ref(&file));
        assert!(find(&root.join("ihp-sg13g2"), "").is_empty());

        let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib");
        let mut s = Script::new(rxc_engine::Engine::new(Env {
            lib_dirs: vec![lib],
        }));
        let tcl = |p: &Path| format!("loadpdk {{{}}}", p.to_string_lossy().replace('\\', "/"));
        let r = s.eval(&tcl(&root)).unwrap();
        assert!(r.contains("sky130_fd_pr: 1 symbols"), "{r}");
        let r = s.eval(&tcl(&root)).unwrap();
        assert!(r.contains("loaded already"), "{r}");
        // the symbol writes the PDK's device into the netlist
        s.eval("xcircuit::instance make sky130_fd_pr::nMOS {0 0}")
            .unwrap();
        let net = s.eval("xcircuit::netlist make").unwrap();
        assert!(net.contains("sky130_fd_pr::nMOS"), "{net}");
        let e = s.eval(&tcl(&root.join("ihp-sg13g2"))).unwrap_err();
        assert!(format!("{e:?}").contains("no PDK symbols"), "{e:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
