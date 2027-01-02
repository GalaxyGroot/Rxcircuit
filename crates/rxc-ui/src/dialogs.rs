// SPDX-License-Identifier: MIT
//! Dialogs: the window versions of the Tk wrapper's prompts (`wrapper.tcl`,
//! `files.tcl`, `library.tcl`, `keyhelp.tcl`, `xchelp.tcl`). Each runs the same Tcl
//! command the Tk dialog's "okay"/"apply" button runs, so it is an undoable engine
//! command.

use crate::core::{tcl_quote, Core, Pending, UiCmd};
use crate::state::ParamList;
use eframe::egui;
use rxc_engine::tools::Tool;
use rxc_script::InterpEval;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The wrapper's `xcircuit::prompt...` procedures (and the other dialog procedures)
/// the window provides.
pub const PROMPTS: [&str; 37] = [
    "promptloadfile",
    "promptsavepage",
    "promptwriteall",
    "promptexecscript",
    "promptaddlibrary",
    "promptloadlibrary",
    "promptsavetech",
    "promptimportfile",
    "promptimportbackground",
    "promptimportgraphic",
    "promptreadedif",
    "promptreadsynopsys",
    "promptimportmatlab",
    "promptimportspice",
    "promptimporttext",
    "prompttargettech",
    "promptreplaceobject",
    "prompttextsize",
    "labelmakeparam",
    "textmod",
    "promptnewfont",
    "promptmargin",
    "promptkern",
    "prompteditparams",
    "promptgridspace",
    "promptdrawingscale",
    "promptsnapspace",
    "promptborderwidth",
    "promptlinewidth",
    "promptelementsize",
    "picknewcolor",
    "promptmakesymbol",
    "promptmakeobject",
    "promptexportpdf",
    "promptsimulate",
    "promptundolimit",
    "promptloadpdk",
];

/// A choice list added to a dialog (`addtechlist`, `addliblist`): a menu button whose
/// value goes into the dialog's command as `key` (`%t`, `%l`; `%v` replaces the
/// dialog's own value) and into the Tcl variable `var` (`XCOps(technology)`, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub key: &'static str,
    pub options: Vec<String>,
    pub value: String,
    pub var: Option<&'static str>,
}

/// A file selection (`.filelist`).
#[derive(Clone, Debug)]
pub struct FileDlg {
    pub title: String,
    /// Extensions listed (empty: all files).
    pub exts: Vec<String>,
    /// Tcl run on "Okay"; `%v` is the chosen path, choice keys their values.
    pub cmd: String,
    pub dir: PathBuf,
    pub name: String,
    pub all: bool,
    pub error: String,
    pub choices: Vec<Choice>,
    /// The command replaces the current page (asks first if it has changes).
    pub replaces_page: bool,
    /// The path field while it is typed in; otherwise it shows `dir`.
    pub(crate) typed: Option<TypedPath>,
}

/// What is being typed or was pasted in a file dialog's path field.
#[derive(Clone, Debug)]
pub(crate) struct TypedPath {
    text: String,
    /// The folder shown when typing began: a relative path starts there.
    base: PathBuf,
    /// The text names something the dialog now shows.
    found: bool,
}

/// The path a user typed or pasted: without the quotes of Windows' "Copy as path", `~` as
/// the home folder, `D:` as the drive's top folder, relative to `base`, `..` resolved.
fn typed_path(text: &str, base: &Path) -> Option<PathBuf> {
    let t = text.trim().trim_matches('"').trim();
    if t.is_empty() {
        return None;
    }
    let home = t.strip_prefix('~').and_then(|rest| {
        let sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
        if !rest.is_empty() && !rest.starts_with(sep) {
            return None;
        }
        Some(crate::rcfile::home()?.join(rest.trim_start_matches(sep)))
    });
    let drive = cfg!(windows) && t.len() == 2 && t.ends_with(':');
    let p = match home {
        Some(p) => p,
        None if drive => PathBuf::from(format!("{t}\\")),
        None => base.join(t),
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    Some(out)
}

impl FileDlg {
    /// Show this folder; the path field follows.
    pub(crate) fn go(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.name.clear();
        self.error.clear();
        self.typed = None;
    }

    /// The path field's text changed: show the folder it names, or the folder of the file
    /// it names with that file chosen. `done`: Enter was pressed or the field was left.
    pub(crate) fn type_path(&mut self, text: &str, done: bool) {
        let base = match self.typed.take() {
            Some(t) => t.base,
            None => self.dir.clone(),
        };
        self.error.clear();
        // a network path is looked up when it is complete: each try can take seconds
        let network = text.trim().trim_matches('"').starts_with("\\\\");
        let path = typed_path(text, &base).filter(|_| done || !(cfg!(windows) && network));
        let split = |p: &Path| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((p.parent()?.to_path_buf(), name))
        };
        let mut found = false;
        if let Some(p) = path {
            if p.is_dir() {
                self.dir = p;
                if !self.saves() {
                    self.name.clear();
                }
                found = true;
            } else if p.is_file() || (done && self.saves()) {
                // (a file to save need not exist, but its folder must)
                if let Some((dir, name)) = split(&p).filter(|(d, _)| d.is_dir()) {
                    (self.dir, self.name) = (dir, name);
                    found = true;
                }
            }
        }
        if !found && !self.saves() {
            self.name.clear();
        }
        if done && found {
            return;
        }
        if done && !text.trim().is_empty() {
            self.error = format!("No such file or folder: {}", text.trim());
        }
        // an emptied field shows the folder again once it is left
        if !(done && text.trim().is_empty()) {
            self.typed = Some(TypedPath {
                text: text.into(),
                base,
                found,
            });
        }
    }

    /// The path field's text.
    pub(crate) fn path_text(&self) -> String {
        match &self.typed {
            Some(t) => t.text.clone(),
            None => self.dir.to_string_lossy().into_owned(),
        }
    }

    /// Whether the command takes a folder: only folders are listed, and "Okay" takes the
    /// one shown (a file in it can still be typed).
    pub(crate) fn takes_folder(&self) -> bool {
        self.cmd.starts_with("loadpdk ")
    }

    /// "Okay" in a dialog that takes a folder: the command, or why not.
    pub(crate) fn folder_command(&self) -> Result<String, String> {
        let p = self.dir.join(&self.name);
        // (joining an empty name leaves a separator at the end)
        let p = if self.name.is_empty() { &self.dir } else { &p };
        if rxc_script::pdk::has_symbols(p) {
            Ok(fill_choices(&self.cmd, &p.to_string_lossy(), &self.choices))
        } else {
            Err(
                "No PDK symbols here. Open the folder with the PDKs, or the PDK's own folder"
                    .into(),
            )
        }
    }

    /// Whether the command writes the chosen file.
    pub(crate) fn saves(&self) -> bool {
        self.cmd
            .split_whitespace()
            .any(|w| w == "save" || w == "exportpdf")
    }
}

/// A one-value prompt (`.dialog`).
#[derive(Clone, Debug)]
pub struct PromptDlg {
    pub title: String,
    pub label: String,
    pub value: String,
    /// Tcl run on "Apply"; `%v` is the value, choice keys their values.
    pub cmd: String,
    pub error: String,
    pub choices: Vec<Choice>,
}

/// The unsaved-changes prompt (`quitcheck`'s `.query`): Save, Discard or Cancel.
#[derive(Clone, Debug)]
pub struct UnsavedDlg {
    pub names: Vec<String>,
    pub pending: Pending,
    pub error: String,
}

/// The parameter manager (`make_parameter_listbox`).
#[derive(Clone, Debug, Default)]
pub struct ParamsDlg {
    /// Key of the row being edited.
    pub key: String,
    pub value: String,
    /// "New..." fields: type (`substring`, `numeric`, `expression`), name, default.
    pub new_type: String,
    pub new_name: String,
    pub new_value: String,
    pub error: String,
}

/// The special-character chooser (`dospecial`): the 256 codes of a font's encoding.
#[derive(Clone, Debug)]
pub struct SpecialDlg {
    pub font: usize,
    pub name: String,
    /// The glyphs drawn in a 16 x 16 grid of `CELL` pixel cells.
    pub atlas: Arc<rxc_render::Image>,
    /// Which codes have a glyph.
    pub present: Vec<bool>,
    pub error: String,
}

/// Size of a cell of the special-character grid, in pixels.
pub const CELL: u32 = 30;

/// An open dialog.
#[derive(Clone, Debug)]
pub enum Dialog {
    File(FileDlg),
    Prompt(PromptDlg),
    Help,
    /// About Rxcircuit.
    About,
    /// The searchable list of menu entries and Tcl commands.
    Catalog(crate::about::CatalogDlg),
    /// The names renumbering changes: old, new.
    Renumber(Vec<(String, String)>),
    /// Where rSVsim is.
    Simulator(crate::simulate::SimulatorDlg),
    /// This window's MCP server and how to connect a client to it.
    Mcp,
    /// The key-binding editor.
    Keys(crate::keyedit::KeysDlg),
    Pages,
    /// The library window: libraries, their objects with a preview, placing (the library
    /// manager and the library directory in one).
    Library {
        lib: usize,
    },
    Params(ParamsDlg),
    /// Pages with changes, written by "Write All".
    WriteAll(Vec<String>),
    Unsaved(UnsavedDlg),
    Special(SpecialDlg),
}

/// Substitute the quoted value into a command template.
pub fn fill(cmd: &str, v: &str) -> String {
    cmd.replace("%v", &tcl_quote(v))
}

/// Substitute the value and the choices into a command template.
pub fn fill_choices(cmd: &str, v: &str, choices: &[Choice]) -> String {
    let mut c = cmd.to_string();
    for ch in choices {
        if ch.key != "%v" {
            c = c.replace(ch.key, &tcl_quote(&ch.value));
        }
    }
    fill(&c, v)
}

fn tcl_list(core: &mut Core, tcl: &str) -> Vec<String> {
    let r = core.script.eval(tcl).unwrap_or_default();
    if let Ok(mut e) = core.script.engine.try_borrow_mut() {
        e.doc.log.clear();
    }
    rxc_tcl::parse_list(&r).unwrap_or_default()
}

fn tcl_var(core: &mut Core, var: &str, default: &str) -> String {
    core.script
        .eval(&format!("set ::{var}"))
        .unwrap_or_else(|_| default.to_string())
}

/// `addtechlist`: the technologies (and `extra`), the current one from
/// `XCOps(technology)`.
fn tech_choice(core: &mut Core, label: &str, extra: &[&str]) -> Choice {
    let mut options = tcl_list(core, "xcircuit::technology list");
    for x in extra {
        if !options.iter().any(|o| o == x) {
            options.push(x.to_string());
        }
    }
    let value = tcl_var(core, "XCOps(technology)", "(user)");
    Choice {
        label: label.into(),
        key: "%t",
        options,
        value,
        var: Some("XCOps(technology)"),
    }
}

/// `addliblist`: the library pages, the current one from `XCOps(library)`.
fn lib_choice(core: &mut Core, label: &str) -> Choice {
    let mut options = tcl_list(core, "xcircuit::library directory list");
    if options.is_empty() {
        if let Ok(e) = core.script.engine.try_borrow() {
            options = e.doc.libs.iter().map(|l| l.name.clone()).collect();
        }
    }
    let mut value = tcl_var(core, "XCOps(library)", "User");
    if !options.contains(&value) {
        if let Some(f) = options.last() {
            value = f.clone();
        }
    }
    Choice {
        label: label.into(),
        key: "%l",
        options,
        value,
        var: Some("XCOps(library)"),
    }
}

fn with_choices(mut d: Dialog, choices: Vec<Choice>) -> Dialog {
    match &mut d {
        Dialog::File(f) => f.choices = choices,
        Dialog::Prompt(p) => p.choices = choices,
        _ => {}
    }
    d
}

fn choices_ui(ui: &mut egui::Ui, core: &mut Core, choices: &mut [Choice], value: &mut String) {
    if choices.is_empty() {
        return;
    }
    // side by side, in one row
    ui.horizontal(|ui| {
        for (k, ch) in choices.iter_mut().enumerate() {
            if k > 0 {
                ui.add_space(12.0);
            }
            ui.label(&ch.label);
            // no options: free text
            if ch.options.is_empty() {
                ui.add(egui::TextEdit::singleline(&mut ch.value).desired_width(140.0));
                continue;
            }
            egui::ComboBox::from_id_salt(("rxc-choice", k))
                .selected_text(ch.value.clone())
                .show_ui(ui, |ui| {
                    for o in ch.options.clone() {
                        if ui.selectable_label(ch.value == o, &o).clicked() {
                            ch.value = o.clone();
                            if ch.key == "%v" {
                                *value = o.clone();
                            }
                            if let Some(v) = ch.var {
                                let _ = core.script.eval(&format!("set ::{v} {}", tcl_quote(&o)));
                            }
                        }
                    }
                });
        }
    });
}

fn file(title: &str, exts: &str, cmd: &str) -> Dialog {
    Dialog::File(FileDlg {
        title: title.into(),
        exts: exts.split_whitespace().map(str::to_string).collect(),
        cmd: cmd.into(),
        dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        name: String::new(),
        all: exts.is_empty(),
        error: String::new(),
        choices: Vec::new(),
        replaces_page: false,
        typed: None,
    })
}

fn prompt(core: &mut Core, label: &str, init: &str, cmd: &str) -> Dialog {
    let value = if init.is_empty() {
        String::new()
    } else {
        core.script.eval(init).unwrap_or_default()
    };
    // the initial query's messages are not news
    if let Ok(mut e) = core.script.engine.try_borrow_mut() {
        e.doc.log.clear();
    }
    Dialog::Prompt(PromptDlg {
        title: label.trim_end_matches(':').into(),
        label: label.into(),
        value,
        cmd: cmd.into(),
        error: String::new(),
        choices: Vec::new(),
    })
}

/// Replace a pattern in the text of the selected labels or of every label on the page.
/// (A copy of the procedure alone: sourcing `text.tcl` would replace Rxcircuit's own
/// windows with the Tk ones.)
// Ported from xcircuit lib/text.tcl (text_regexp)
const SEARCH_REPLACE: &str = "apply {{searchstr replacestr mode} {
  if {[string match select* $mode]} {
    set partlist [select get]; set resel 1
  } else {
    deselect selected; set partlist [object parts]; set resel 0
  }
  config suspend true
  undo series start
  foreach j $partlist {
    if {[element $j type] ne \"Label\"} continue
    set newparts {}
    set modified 0
    foreach k [lindex [label $j list] 0] {
      if {[lindex $k 0] eq \"Text\"} {
        set tstring [lindex $k 1]
        set newt [regsub [list $searchstr] $tstring $replacestr]
        lappend newparts [lreplace $k 1 1 $newt]
        if {$newt ne $tstring} {set modified 1}
      } else {
        lappend newparts $k
      }
    }
    if {$modified} {label $j replace $newparts}
  }
  if {$resel} {catch {select $partlist}}
  undo series end
  refresh
  config suspend false
} ::xcircuit}";

const LIBSCRIPT: &str = "source [file join $::XCIRCUIT_LIB_DIR";

/// The dialog of prompt procedure `name` (called with `args`).
pub fn for_prompt(core: &mut Core, name: &str, args: &[String]) -> Dialog {
    let lib = |s: &str, call: &str| format!("{LIBSCRIPT} {s}]; {call} %v");
    match name {
        "promptloadfile" => {
            let mut d = file(
                "Select file to load",
                "ps eps",
                "xcircuit::page load %v -replace %t -target %l",
            );
            if let Dialog::File(f) = &mut d {
                f.replaces_page = true;
            }
            let c = vec![
                tech_choice(core, "Replace from:", &["(user)", "all", "none"]),
                lib_choice(core, "Target library:"),
            ];
            with_choices(d, c)
        }
        "promptsavepage" => file("Save page as", "ps", "xcircuit::page save %v"),
        "promptexportpdf" => {
            let mut d = file("Export PDF", "pdf", "exportpdf %p %v");
            if let Dialog::File(f) = &mut d {
                let drawing = tcl_list(core, "list [xcircuit::page filename]");
                let stem = drawing
                    .first()
                    .and_then(|n| Path::new(n).file_stem())
                    .map(|s| s.to_string_lossy().into_owned());
                f.name = format!("{}.pdf", stem.as_deref().unwrap_or("drawing"));
            }
            let pages = Choice {
                label: "Pages:".into(),
                key: "%p",
                options: vec!["Current page".into(), "All pages".into()],
                value: "Current page".into(),
                var: None,
            };
            with_choices(d, vec![pages])
        }
        "promptsimulate" => file(
            "Select the test circuit (it includes the drawing's netlist)",
            "cir sp spice ckt net",
            "simulate %v",
        ),
        "promptloadpdk" => file(
            "Select the folder with the PDKs, or one PDK such as sky130A",
            "",
            "loadpdk %v",
        ),
        "promptexecscript" => file("Select script to execute", "tcl xcircuitrc", "source %v"),
        "promptloadlibrary" => {
            let d = file(
                "Select technology file to load",
                "lps",
                "xcircuit::library %l load %v",
            );
            let c = vec![lib_choice(core, "Load to which library page:")];
            with_choices(d, c)
        }
        "promptsavetech" => {
            let d = file(
                "Filename to save technology as",
                "lps",
                "xcircuit::technology save %t %v",
            );
            let c = vec![tech_choice(core, "Save which technology:", &["(user)"])];
            with_choices(d, c)
        }
        "promptimportfile" => file(
            "Select file to import",
            "ps eps",
            "xcircuit::page import xcircuit %v",
        ),
        "promptimportbackground" => file(
            "Select file to use as background",
            "ps eps",
            "xcircuit::page import background %v",
        ),
        "promptimportgraphic" => file(
            "Select graphic image",
            "pnm ppm gif jpg png",
            "xcircuit::graphic make %v {0 0} 1",
        ),
        "promptimportspice" => file(
            "Select SPICE file to import",
            "spice spc spi ckt sp cir",
            "xcircuit::page import spice %v",
        ),
        "promptimporttext" => file("Select text file", "", "xcircuit::importtext %v"),
        "promptreadedif" => file(
            "Select EDIF 2.0.0 file to parse",
            "edf edif",
            &lib("edif.tcl", "read_edif"),
        ),
        "promptreadsynopsys" => file(
            "Select Synopsys symbol library file to parse",
            "slib synopsys",
            &lib("synopsys.tcl", "read_synopsys"),
        ),
        "promptimportmatlab" => file(
            "Select Matlab PostScript file to import",
            "ps",
            &lib("matgen.tcl", "matgen"),
        ),
        "promptaddlibrary" => prompt(
            core,
            "Name of new library page:",
            "",
            "xcircuit::library make %v",
        ),
        "prompttargettech" => {
            let objs = args.first().cloned().unwrap_or_default();
            let cmd = format!("xcircuit::technology objects %v {}", tcl_quote(&objs));
            let mut d = prompt(core, "Target technology:", "", &cmd);
            let mut c = tech_choice(core, "Technology:", &[]);
            c.key = "%v";
            if let Dialog::Prompt(p) = &mut d {
                p.value = c.value.clone();
            }
            with_choices(d, vec![c])
        }
        "promptreplaceobject" => prompt(
            core,
            "Name of replacement object:",
            "",
            "xcircuit::element selected object %v",
        ),
        "prompttextsize" => prompt(
            core,
            "Text scale:",
            "xcircuit::label scale",
            "xcircuit::label scale %v",
        ),
        "labelmakeparam" => prompt(
            core,
            "Parameter name:",
            "",
            "xcircuit::parameter make substring %v",
        ),
        "textmod" => {
            // search and replace in the labels (`.textmod`, `text_regexp`)
            let cmd = format!("{SEARCH_REPLACE} %v %r %m");
            let entry = |label: &str, key, options: &[&str]| Choice {
                label: label.into(),
                key,
                options: options.iter().map(|o| o.to_string()).collect(),
                value: options.first().copied().unwrap_or_default().into(),
                var: None,
            };
            let mut d = prompt(core, "Search for:", "", &cmd);
            if let Dialog::Prompt(p) = &mut d {
                p.title = "Modify text".into();
            }
            with_choices(
                d,
                vec![
                    entry("Replace with:", "%r", &[]),
                    entry("In:", "%m", &["selected text", "all text in page"]),
                ],
            )
        }
        "promptnewfont" => prompt(core, "Font name:", "", "xcircuit::loadfont %v"),
        "promptmargin" => prompt(
            core,
            "Margin amount:",
            "",
            "xcircuit::label insert margin %v",
        ),
        "promptkern" => prompt(core, "Kern amount:", "", "xcircuit::label insert kern %v"),
        "promptgridspace" => prompt(
            core,
            "Grid spacing:",
            "xcircuit::config grid space",
            "xcircuit::config grid spacing %v",
        ),
        "promptundolimit" => prompt(
            core,
            "Undo steps to keep (1 to 30):",
            "undo limit",
            "undo limit %v; xcircuit::saveundolimit",
        ),
        "promptdrawingscale" => prompt(
            core,
            "Drawing scale:",
            "xcircuit::config drawingscale",
            "xcircuit::config drawingscale %v",
        ),
        "promptsnapspace" => prompt(
            core,
            "Snap spacing:",
            "xcircuit::config snap space",
            "xcircuit::config snap spacing %v",
        ),
        "promptborderwidth" => prompt(
            core,
            "Linewidth scale:",
            "xcircuit::border get",
            "xcircuit::border set %v",
        ),
        "promptlinewidth" => prompt(
            core,
            "Page linewidth scaling:",
            "xcircuit::config linewidth",
            "xcircuit::config linewidth %v",
        ),
        "promptelementsize" => prompt(
            core,
            "Element scale:",
            "xcircuit::element scale",
            "xcircuit::element scale %v",
        ),
        "picknewcolor" => prompt(
            core,
            "New color (name or #rrggbb):",
            "",
            "xcircuit::color add %v",
        ),
        "promptmakesymbol" => {
            let d = prompt(
                core,
                "Name for new object:",
                "xcircuit::page label",
                "xcircuit::symbol make %v %l",
            );
            let c = vec![lib_choice(core, "Place in:")];
            with_choices(d, c)
        }
        "promptmakeobject" => {
            let d = prompt(
                core,
                "Name for new object:",
                "",
                "xcircuit::object make %v %l",
            );
            let c = vec![lib_choice(core, "Place in:")];
            with_choices(d, c)
        }
        "prompteditparams" => Dialog::Params(ParamsDlg {
            new_type: "substring".into(),
            ..ParamsDlg::default()
        }),
        "promptwriteall" => Dialog::WriteAll(changed_pages(core)),
        _ => Dialog::Help,
    }
}

/// "n: filename" of the pages with unsaved changes.
fn changed_pages(core: &mut Core) -> Vec<String> {
    let r = core.script.eval(
        "set _o {}\n\
         for {set _i 1} {$_i <= [page links all]} {incr _i} {\n\
           if {[catch {page $_i changes} _c] || $_c == 0} continue\n\
           lappend _o \"$_i: [page $_i filename]\"\n\
         }\n\
         set _o",
    );
    let _ = core.script.eval("unset -nocomplain _o _i _c");
    match r {
        Ok(s) => rxc_tcl::parse_list(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// The Key Bindings window (`keyhelp.tcl`, made an editor: [`crate::keyedit`]).
pub fn key_help(core: &mut Core) -> Dialog {
    let _ = core;
    Dialog::Keys(crate::keyedit::KeysDlg::default())
}

/// The logo, name and version at the top of the Help window.
fn help_header(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        crate::about::logo(ui, 56.0);
        ui.vertical(|ui| {
            ui.heading("Rxcircuit");
            ui.label(concat!("Version ", env!("CARGO_PKG_VERSION")));
        });
    });
    ui.separator();
}

const HELP: &str = "\
Rxcircuit: XCircuit in Rust.

Mouse: the left button does what the toolbar button chosen last does (select, by \
default); the middle button selects and drags, the right button cancels. A press held \
longer than 0.2 s is a drag. The wheel pans; Ctrl+wheel or a pinch zooms.

Keys are XCircuit's bindings (Options > Key Bindings lists and changes them): w wire, b box, a arc, \
s spline, t text, m move, c copy, e edit, d delete, r rotate, f flip, u undo, \
Shift+U redo, z / Z zoom in/out, v full view, Escape cancels.

File > Terminal > Tcl Console (key %) opens a Tcl prompt on the same document: every \
xcircuit:: command works there, and every change made there is undoable. \
File > Terminal > Shell opens a terminal running your shell (a separate process, with \
rxcircuit first on PATH).";

fn list_dir(d: &FileDlg) -> (Vec<String>, Vec<String>) {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&d.dir) {
        for e in rd.flatten().take(5000) {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if e.path().is_dir() {
                dirs.push(name);
            } else {
                let ext = Path::new(&name)
                    .extension()
                    .map(|x| x.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if (d.all && !d.takes_folder()) || d.exts.iter().any(|x| *x == ext || *x == name) {
                    files.push(name);
                }
            }
        }
    }
    dirs.sort();
    files.sort();
    (dirs, files)
}

/// Work a dialog leaves for after it is drawn.
type Then = Box<dyn FnOnce(&mut Core)>;

/// What a dialog asks for after it is drawn.
pub(crate) enum Outcome {
    Keep,
    Close,
    Run(String),
    /// Run Tcl that replaces the current page ([`Core::run_over_page`]).
    RunOverPage(String),
}

/// Height of the file list in a file dialog.
const FILE_LIST_HEIGHT: f32 = 96.0;

fn file_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut FileDlg) -> Outcome {
    let mut out = Outcome::Keep;
    ui.horizontal(|ui| {
        if ui.button("Up").clicked() {
            if let Some(p) = d.dir.parent() {
                let p = p.to_path_buf();
                d.go(p);
            }
        }
        let mut text = d.path_text();
        let field = egui::TextEdit::singleline(&mut text)
            .id_salt("rxc-file-path")
            .desired_width(f32::INFINITY)
            .show(ui);
        let r = (field.response.response).on_hover_text("Type or paste a folder or a file");
        if r.gained_focus() {
            // all of it is selected, so that a pasted path takes its place
            use egui::text::{CCursor, CCursorRange};
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
            let mut state = field.state;
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), r.id);
        }
        if r.changed() {
            d.type_path(&text, false);
        }
        if r.lost_focus() && d.typed.is_some() {
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            d.type_path(&text, true);
            if enter && !d.error.is_empty() {
                r.request_focus();
            } else if enter && !d.saves() && (d.takes_folder() || !d.name.is_empty()) {
                // the path of a file: as Okay (saving still asks for a click)
                out = Outcome::Run(String::new());
            }
        }
    });
    let (dirs, mut files) = list_dir(d);
    // a chosen file shows even when the list's filter would hide it
    if !d.saves() && !d.name.is_empty() && !files.contains(&d.name) && d.dir.join(&d.name).is_file()
    {
        files.insert(0, d.name.clone());
    }
    // the list in its own box, as a list view: names run down, then on into the next
    // column, and the list scrolls sideways
    egui::Frame::group(ui.style()).show(ui, |ui| {
        // (the mouse wheel scrolls it too)
        ui.style_mut().always_scroll_the_only_direction = true;
        egui::ScrollArea::horizontal()
            .max_height(FILE_LIST_HEIGHT)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_height(FILE_LIST_HEIGHT);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                let gap = ui.spacing().item_spacing.y;
                let row = ui.spacing().interact_size.y + gap;
                let rows = (((FILE_LIST_HEIGHT + gap) / row) as usize).max(1);
                // folders first, marked with "/"
                let entries: Vec<(&String, bool)> = dirs
                    .iter()
                    .map(|n| (n, true))
                    .chain(files.iter().map(|n| (n, false)))
                    .collect();
                let mut enter = None;
                ui.horizontal_top(|ui| {
                    for column in entries.chunks(rows) {
                        ui.vertical(|ui| {
                            for &(n, is_dir) in column {
                                if is_dir {
                                    if ui.selectable_label(false, format!("{n}/")).clicked() {
                                        enter = Some(n.clone());
                                    }
                                    continue;
                                }
                                let r = ui.selectable_label(d.name == *n, n);
                                if r.clicked() {
                                    d.name = n.clone();
                                    d.typed = None;
                                    d.error.clear();
                                }
                                if r.double_clicked() {
                                    d.name = n.clone();
                                    out = Outcome::Run(String::new());
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }
                });
                if let Some(n) = enter {
                    let p = d.dir.join(n);
                    d.go(p);
                }
            });
    });
    if !d.takes_folder() {
        ui.checkbox(&mut d.all, "Show all files");
    }
    let mut name = d.name.clone();
    choices_ui(ui, core, &mut d.choices, &mut name);
    // only saving needs a name that is not in the list
    if d.saves() {
        ui.horizontal(|ui| {
            ui.label("File:");
            let r = ui.text_edit_singleline(&mut d.name);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                out = Outcome::Run(String::new());
            }
        });
    }
    if !d.error.is_empty() {
        ui.colored_label(egui::Color32::RED, &d.error);
    }
    ui.horizontal(|ui| {
        #[cfg(not(target_arch = "wasm32"))]
        if ui.button("Browse…").clicked() {
            crate::browse::browse(d);
        }
        if ui.button("Okay").clicked() {
            out = Outcome::Run(String::new());
        }
        if ui.button("Cancel").clicked() {
            out = Outcome::Close;
        }
    });
    if let Outcome::Run(_) = out {
        let p = if Path::new(&d.name).is_absolute() {
            PathBuf::from(&d.name)
        } else {
            d.dir.join(&d.name)
        };
        // the path field names nothing: its message stays
        if d.typed.as_ref().is_some_and(|t| !t.found) {
            return Outcome::Keep;
        }
        if d.takes_folder() {
            return match d.folder_command() {
                Ok(tcl) => Outcome::Run(tcl),
                Err(e) => {
                    d.error = e;
                    Outcome::Keep
                }
            };
        }
        if p.is_dir() {
            d.go(p);
            return Outcome::Keep;
        }
        if d.name.is_empty() {
            return Outcome::Keep;
        }
        let tcl = fill_choices(&d.cmd, &p.to_string_lossy(), &d.choices);
        if d.replaces_page {
            return Outcome::RunOverPage(tcl);
        }
        return Outcome::Run(tcl);
    }
    out
}

/// The grid's look, with the snap spacing (the dots follow the finer of grid and snap).
/// Applies at once, as Options > Grid > Grid Type does.
fn grid_type_ui(ui: &mut egui::Ui, core: &mut Core) {
    let Ok(dots) = core
        .script
        .engine
        .try_borrow()
        .map(|e| e.settings.grid_dots)
    else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label("Grid type:");
        for (label, value) in [("Line", false), ("Dot", true)] {
            if ui.radio(dots == value, label).clicked() {
                core.ui_cmd(crate::core::UiCmd::GridStyle(value));
            }
        }
    });
}

fn prompt_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut PromptDlg) -> Outcome {
    let mut out = Outcome::Keep;
    ui.label(&d.label);
    let r = ui.text_edit_singleline(&mut d.value);
    choices_ui(ui, core, &mut d.choices, &mut d.value);
    if d.cmd.starts_with("xcircuit::config snap spacing") {
        grid_type_ui(ui, core);
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if !d.error.is_empty() {
        ui.colored_label(egui::Color32::RED, &d.error);
    }
    ui.horizontal(|ui| {
        if ui.button("Apply").clicked() || enter {
            out = Outcome::Run(fill_choices(&d.cmd, &d.value, &d.choices));
        }
        if ui.button("Close").clicked() {
            out = Outcome::Close;
        }
    });
    out
}

/// Names of a library's objects.
fn library_objects(core: &Core, lib: usize) -> (Vec<String>, Vec<String>) {
    let Ok(e) = core.script.engine.try_borrow() else {
        return (Vec::new(), Vec::new());
    };
    let libs = e.doc.libs.iter().map(|l| l.name.clone()).collect();
    let objs = e
        .doc
        .libs
        .get(lib)
        .map(|l| {
            l.objects
                .iter()
                .filter_map(|o| e.doc.obj(*o).map(|o| o.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    (libs, objs)
}

/// The Library Manager's preview of object `name`: rendered once per object and size
/// (cached as a texture in the dialog's memory).
fn library_preview(ui: &mut egui::Ui, core: &mut Core, lib: usize, name: &str, side: f32) {
    let ppp = ui.ctx().pixels_per_point();
    let px = ((side * ppp).round() as u32).clamp(64, 1024);
    let id = egui::Id::unique(("rxc-libmgr-preview", lib, name, px));
    let tex = match ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        Some(t) => Some(t),
        None => core.preview_object(lib, name, px, px).map(|img| {
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [img.width as usize, img.height as usize],
                &img.data,
            );
            let t =
                ui.ctx()
                    .load_texture(format!("libmgr-{name}"), ci, egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
            t
        }),
    };
    match tex {
        Some(t) => {
            ui.add(
                egui::Image::new(&t)
                    .fit_to_exact_size(egui::vec2(side, side))
                    .bg_fill(egui::Color32::WHITE),
            );
        }
        None => {
            ui.weak("(no preview)");
        }
    }
}

/// The width of a list column: its longest entry in the body font, plus the selection
/// padding, within 90..260 points.
fn text_column_width(ui: &egui::Ui, items: impl Iterator<Item = String>) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let w = items
        .map(|t| {
            ui.fonts_mut(|f| f.layout_no_wrap(t, font.clone(), egui::Color32::WHITE))
                .size()
                .x
        })
        .fold(0.0f32, f32::max);
    (w + 2.0 * ui.spacing().button_padding.x + 8.0).clamp(90.0, 260.0)
}

/// An object's name without its library prefix ("analog::capacitor" -> "capacitor").
fn short_name(n: &str) -> &str {
    n.rsplit("::").next().unwrap_or(n)
}

/// What was clicked in the page directory (page numbers 1-based).
enum PageClick {
    Page(usize),
    /// The "+" box with a free slot: a new page there.
    NewIn(usize),
    /// The "+" box with every slot used: a new page after the last.
    NewAfter,
}

/// The page directory (`composepagelib`): page slots 1-8 in XCircuit's red boxes (a
/// thumbnail and the name for used pages, empty boxes for free slots; more slots when
/// more pages are used), then one "+" box for a new page: a 3 x 3 grid by default.
fn page_grid(ui: &mut egui::Ui, core: &mut Core) -> Option<PageClick> {
    const CELL: f32 = 150.0;
    const COLS: usize = 3;
    let (slots, current, names) = match core.script.engine.try_borrow() {
        Ok(e) => (
            e.doc.pages.len(),
            e.doc.page,
            e.doc
                .pages
                .iter()
                .map(|p| {
                    p.pageinst
                        .as_ref()
                        .and_then(|i| e.doc.obj(i.thisobject))
                        .map(|o| o.name.clone())
                })
                .collect::<Vec<_>>(),
        ),
        Err(_) => return None,
    };
    let in_page = matches!(
        core.script.engine.try_borrow().map(|e| e.top),
        Ok(rxc_engine::InstRef::Page(_))
    );
    ui.label("Click a page to go to it (an empty box starts that page); + adds a new page.");
    // eight page slots (3 x 3 with the "+" box as the ninth), or every slot up to the
    // last used page when more are used
    let last_used = (0..slots)
        .rev()
        .find(|i| names.get(*i).is_some_and(|n| n.is_some()))
        .map_or(0, |i| i + 1);
    let used: Vec<usize> = (0..slots.min(last_used.max(8))).collect();
    let free = (0..slots).find(|i| names.get(*i).is_some_and(|n| n.is_none()));
    let ppp = ui.ctx().pixels_per_point();
    let px = ((CELL * ppp).round() as u32).clamp(32, 512);
    let red = egui::Color32::from_rgb(220, 30, 30);
    let mut clicked = None;
    egui::ScrollArea::vertical().show(ui, |ui| {
        egui::Grid::new("rxc-page-grid")
            .spacing(egui::vec2(8.0, 8.0))
            .show(ui, |ui| {
                let mut cell = 0usize;
                for &slot in &used {
                    ui.vertical(|ui| {
                        let (rect, r) = ui.allocate_exact_size(
                            egui::vec2(CELL, CELL * 0.77),
                            egui::Sense::click(),
                        );
                        let p = ui.painter();
                        p.rect_filled(rect, 0.0, egui::Color32::WHITE);
                        if names.get(slot).is_some_and(|n| n.is_some()) {
                            let id =
                                egui::Id::unique(("rxc-page-thumb", slot, px, core.generation));
                            let tex = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id));
                            let tex = tex.or_else(|| {
                                let h = (px as f32 * 0.77) as u32;
                                core.preview_page(slot, px, h).map(|img| {
                                    let ci = egui::ColorImage::from_rgba_unmultiplied(
                                        [img.width as usize, img.height as usize],
                                        &img.data,
                                    );
                                    let t = ui.ctx().load_texture(
                                        format!("page-thumb-{slot}"),
                                        ci,
                                        egui::TextureOptions::LINEAR,
                                    );
                                    ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
                                    t
                                })
                            });
                            if let Some(t) = tex {
                                ui.painter().image(
                                    t.id(),
                                    rect.shrink(3.0),
                                    egui::Rect::from_min_max(
                                        egui::pos2(0.0, 0.0),
                                        egui::pos2(1.0, 1.0),
                                    ),
                                    egui::Color32::WHITE,
                                );
                            }
                        }
                        let is_current = in_page && slot == current;
                        let stroke = if r.hovered() {
                            egui::Stroke::new(2.5, egui::Color32::from_rgb(0, 160, 0))
                        } else if is_current {
                            egui::Stroke::new(2.5, red)
                        } else {
                            egui::Stroke::new(1.0, red)
                        };
                        ui.painter()
                            .rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
                        let label = match names.get(slot).cloned().flatten() {
                            Some(n) => format!("{}: {n}", slot + 1),
                            None => format!("{}", slot + 1),
                        };
                        ui.add_sized(
                            [CELL, 16.0],
                            egui::Label::new(egui::RichText::new(label).small()).truncate(),
                        );
                        if r.clicked() {
                            clicked = Some(PageClick::Page(slot + 1));
                        }
                    });
                    cell += 1;
                    if cell % COLS == 0 {
                        ui.end_row();
                    }
                }
                // one box to add a page
                ui.vertical(|ui| {
                    let (rect, r) =
                        ui.allocate_exact_size(egui::vec2(CELL, CELL * 0.77), egui::Sense::click());
                    let hover = r.hovered();
                    let col = if hover {
                        egui::Color32::from_rgb(0, 160, 0)
                    } else {
                        egui::Color32::from_gray(150)
                    };
                    let p = ui.painter();
                    p.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
                    p.rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(if hover { 2.5 } else { 1.0 }, col),
                        egui::StrokeKind::Inside,
                    );
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "+",
                        egui::FontId::proportional(44.0),
                        col,
                    );
                    ui.add_sized(
                        [CELL, 16.0],
                        egui::Label::new(egui::RichText::new("New page").small()),
                    );
                    if r.on_hover_text("add a new page").clicked() {
                        clicked = Some(match free {
                            Some(f) => PageClick::NewIn(f + 1),
                            None => PageClick::NewAfter,
                        });
                    }
                });
            });
    });
    clicked
}

/// Draw the open dialogs and run what they ask for.
pub fn show(ctx: &egui::Context, core: &mut Core) {
    let mut dialogs = std::mem::take(&mut core.dialogs);
    let mut keep = Vec::new();
    for (k, mut d) in dialogs.drain(..).enumerate() {
        let mut open = true;
        let title = match &d {
            Dialog::File(f) => f.title.clone(),
            Dialog::Prompt(p) => p.title.clone(),
            Dialog::Help => "Help".into(),
            Dialog::About => "About Rxcircuit".into(),
            Dialog::Catalog(_) => "Command Catalog".into(),
            Dialog::Renumber(_) => "Renumber Components".into(),
            Dialog::Simulator(_) => "Simulator Settings".into(),
            Dialog::Mcp => "Rxcircuit MCP Server".into(),
            Dialog::Keys(_) => "Key Bindings".into(),
            Dialog::Pages => "Page Directory".into(),
            Dialog::Library { .. } => "Libraries".into(),
            Dialog::Params(_) => "Parameters".into(),
            Dialog::WriteAll(_) => "Write All".into(),
            Dialog::Unsaved(_) => "Unsaved changes".into(),
            Dialog::Special(_) => "Special character".into(),
        };
        let mut outcome = Outcome::Keep;
        let mut then: Option<Then> = None;
        let size = match &d {
            Dialog::File(_) => [560.0, 480.0],
            Dialog::Params(_) => [600.0, 480.0],
            Dialog::Special(_) => [CELL as f32 * 16.0 + 40.0, CELL as f32 * 16.0 + 130.0],
            Dialog::Keys(_) => [700.0, 640.0],
            // three 150-point page boxes per row, three rows visible (scroll for more)
            Dialog::Pages => [500.0, 540.0],
            Dialog::Library { .. } => [760.0, 580.0],
            Dialog::Help => [460.0, 360.0],
            Dialog::About => [480.0, 430.0],
            Dialog::Catalog(_) => [820.0, 600.0],
            Dialog::Renumber(_) => [460.0, 300.0],
            Dialog::Simulator(_) => [600.0, 260.0],
            Dialog::Mcp => [600.0, 420.0],
            _ => [420.0, 220.0],
        };
        let _ = k;
        crate::window::host(
            ctx,
            ("rxc-dialog", std::mem::discriminant(&d)),
            &title,
            size,
            &mut open,
            |ui| {
                outcome = match &mut d {
                    Dialog::File(f) => file_ui(ui, core, f),
                    Dialog::Prompt(p) => prompt_ui(ui, core, p),
                    Dialog::Unsaved(u) => unsaved_ui(ui, core, u),
                    Dialog::Special(sp) => special_ui(ui, sp),
                    Dialog::Mcp => crate::mcp::show(ui, core),
                    Dialog::About => crate::about::about_ui(ui),
                    Dialog::Renumber(c) => crate::numbers::show(ui, c),
                    Dialog::Simulator(s) => crate::simulate::show(ui, core, s),
                    Dialog::Catalog(c) => {
                        use crate::about::Chosen;
                        match crate::about::catalog_ui(ui, c) {
                            Some(Chosen::Menu(path)) => {
                                then = Some(Box::new(move |c: &mut Core| {
                                    if let Err(e) = c.run_menu(&path) {
                                        c.status = e;
                                    }
                                }));
                            }
                            Some(Chosen::Type(tcl)) => {
                                then = Some(Box::new(move |c: &mut Core| {
                                    c.console.cursor = tcl.len();
                                    c.console.input = tcl;
                                    c.console.raise();
                                }));
                            }
                            None => {}
                        }
                        Outcome::Keep
                    }
                    Dialog::Help => {
                        help_header(ui);
                        ui.label(HELP);
                        if ui.button("Key Bindings...").clicked() {
                            then = Some(Box::new(|c: &mut Core| c.ui_cmd(UiCmd::KeyHelp)));
                        }
                        Outcome::Keep
                    }
                    Dialog::Keys(k) => {
                        crate::keyedit::keys_ui(ui, core, k);
                        Outcome::Keep
                    }
                    Dialog::Pages => {
                        let mut o = Outcome::Keep;
                        if let Some(n) = page_grid(ui, core) {
                            // a page: go there (as clicking it in XCircuit's page
                            // directory); the "+" box: a new page in the first free slot,
                            // or after the last slot when all are used (`page make`)
                            let tcl = match n {
                                PageClick::Page(n) => format!("xcircuit::page {n}"),
                                PageClick::NewIn(n) => format!("xcircuit::page {n}"),
                                PageClick::NewAfter => "xcircuit::page make".to_string(),
                            };
                            then = Some(Box::new(move |c: &mut Core| {
                                if let Err(e) = c.eval(&tcl) {
                                    c.status = e;
                                }
                                c.focus_main = true;
                            }));
                            o = Outcome::Close;
                        }
                        o
                    }
                    Dialog::Library { lib } => {
                        // a skinny solid scroll bar at the column's edge (by the dividing
                        // line), beside the names rather than over them
                        ui.spacing_mut().scroll = egui::style::ScrollStyle {
                            bar_width: 3.0,
                            bar_inner_margin: 3.0,
                            bar_outer_margin: 0.0,
                            handle_min_length: 16.0,
                            dormant_handle_opacity: 0.45,
                            active_handle_opacity: 0.7,
                            interact_handle_opacity: 0.9,
                            dormant_background_opacity: 0.0,
                            active_background_opacity: 0.15,
                            interact_background_opacity: 0.25,
                            ..egui::style::ScrollStyle::solid()
                        };
                        let (libs, objs) = library_objects(core, *lib);
                        let counts: Vec<usize> = core
                            .script
                            .engine
                            .try_borrow()
                            .map(|e| e.doc.libs.iter().map(|l| l.objects.len()).collect())
                            .unwrap_or_default();
                        let mut o = Outcome::Keep;
                        let sel_id = egui::Id::unique(("rxc-libmgr-selected", *lib));
                        let mut selected: Option<String> =
                            ui.ctx().data(|d| d.get_temp::<String>(sel_id));
                        let mut hovered: Option<String> = None;
                        let mut place: Option<String> = None;
                        let mut show_page: Option<usize> = None;
                        // the window's buttons (click an object to see it; double-click or
                        // Place puts it in the drawing)
                        ui.horizontal(|ui| {
                            if ui
                                .button("Show library page")
                                .on_hover_text("all objects of this library in the drawing window")
                                .clicked()
                            {
                                show_page = Some(*lib);
                            }
                            // add libraries: a library file as a new library, a file
                            // into an existing one (XCircuit's Load Technology), or
                            // an empty library (XCircuit's New Library Page)
                            if ui
                                .button("Load library…")
                                .on_hover_text("load a library file (.lps) as a new library")
                                .clicked()
                            {
                                then = Some(Box::new(|c: &mut Core| {
                                    c.open(file(
                                "Load a library file as a new library",
                                "lps",
                                "set ::rxc_newlib [llength [xcircuit::library directory list]]; \
                                 xcircuit::library make; \
                                 xcircuit::library $::rxc_newlib load %v",
                            ))
                                }));
                            }
                            if ui
                                .button("Load into…")
                                .on_hover_text("load a library file into an existing library")
                                .clicked()
                            {
                                then = Some(Box::new(|c: &mut Core| {
                                    if let Err(e) = c.eval("xcircuit::promptloadlibrary") {
                                        c.status = e;
                                    }
                                }));
                            }
                            if ui
                                .button("New library")
                                .on_hover_text("add an empty library")
                                .clicked()
                            {
                                let n = libs.len().saturating_sub(1);
                                then = Some(Box::new(move |c: &mut Core| {
                                    match c.eval("xcircuit::library make") {
                                        // show the new one (before the User Library)
                                        Ok(_) => c.open(Dialog::Library { lib: n }),
                                        Err(e) => c.status = e,
                                    }
                                }));
                            }
                        });
                        ui.add_space(2.0);
                        // the columns take the window's height above the one-line status
                        let status_h = ui.text_style_height(&egui::TextStyle::Body)
                            + 6.0 // the separator
                            + 2.0 * ui.spacing().item_spacing.y;
                        let row = egui::vec2(
                            ui.available_width(),
                            (ui.available_height() - status_h).max(120.0),
                        );
                        let top = egui::Layout::left_to_right(egui::Align::Min);
                        ui.allocate_ui_with_layout(row, top, |ui| {
                            ui.set_min_height(row.y);
                            // libraries (the library directory)
                            ui.vertical(|ui| {
                                ui.set_width(text_column_width(
                                    ui,
                                    libs.iter().enumerate().map(|(i, n)| {
                                        format!("{n}  ({})", counts.get(i).copied().unwrap_or(0))
                                    }),
                                ));
                                ui.strong("Libraries");
                                egui::ScrollArea::vertical()
                                    .id_salt("rxc-libmgr-libs")
                                    .max_height(ui.available_height())
                                    .show(ui, |ui| {
                                        for (i, n) in libs.iter().enumerate() {
                                            let c = counts.get(i).copied().unwrap_or(0);
                                            let r = ui
                                                .selectable_label(*lib == i, format!("{n}  ({c})"));
                                            if r.double_clicked() {
                                                show_page = Some(i);
                                            } else if r.clicked() {
                                                *lib = i;
                                            }
                                            r.on_hover_text("double-click: show the library page");
                                        }
                                    });
                            });
                            ui.separator();
                            // the object list and the preview sit side by side, no gap
                            // between the list's scroll bar and the preview
                            ui.spacing_mut().item_spacing.x = 0.0;
                            // objects of the chosen library
                            ui.vertical(|ui| {
                                // as wide as the longest object name (plus the scroll bar)
                                ui.set_width(
                                    text_column_width(
                                        ui,
                                        objs.iter().map(|n| short_name(n).to_string()).chain(
                                            std::iter::once(format!("Objects ({})", objs.len())),
                                        ),
                                    ) + 6.0,
                                );
                                ui.strong(format!("Objects ({})", objs.len()));
                                egui::ScrollArea::vertical()
                                    .id_salt("rxc-libmgr-list")
                                    // fill the column: the bar sits at its right edge,
                                    // right next to the preview
                                    .auto_shrink([false, false])
                                    .max_height(ui.available_height())
                                    .show(ui, |ui| {
                                        if objs.is_empty() {
                                            ui.weak("(empty library)");
                                        }
                                        for n in &objs {
                                            let is_sel = selected.as_deref() == Some(n.as_str());
                                            // the object's own name ("capacitor"); the
                                            // full "analog::capacitor" on hover
                                            let r = ui
                                                .selectable_label(is_sel, short_name(n))
                                                .on_hover_text(n);
                                            if r.hovered() {
                                                hovered = Some(n.clone());
                                            }
                                            if r.double_clicked() {
                                                place = Some(n.clone());
                                            } else if r.clicked() {
                                                selected = Some(n.clone());
                                            }
                                        }
                                    });
                            });
                            // no dividing line: the preview starts right at the object
                            // list's scroll bar
                            // preview of the hovered object, else the selected one
                            ui.vertical(|ui| {
                                let shown = hovered.clone().or_else(|| selected.clone());
                                match &shown {
                                    Some(n) => {
                                        ui.strong(short_name(n)).on_hover_text(n);
                                        let below = ui.spacing().interact_size.y
                                            + 2.0 * ui.spacing().item_spacing.y;
                                        let side = ui
                                            .available_width()
                                            .min(ui.available_height() - below)
                                            .clamp(120.0, 400.0);
                                        library_preview(ui, core, *lib, n, side);
                                        if let Some(sname) = &selected {
                                            if ui
                                                .button("Place")
                                                .on_hover_text(format!(
                                                    "place {sname} in the drawing"
                                                ))
                                                .clicked()
                                            {
                                                place = Some(sname.clone());
                                            }
                                        }
                                    }
                                    None => {
                                        ui.weak("Select an object to see it here.");
                                    }
                                }
                            });
                        });
                        // status line: what the pointer or the selection is
                        ui.separator();
                        let lib_name = libs.get(*lib).cloned().unwrap_or_default();
                        match hovered.as_ref().or(selected.as_ref()) {
                            Some(n) => ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("{n}  —  in {lib_name}")).weak(),
                                )
                                .truncate(),
                            ),
                            None => ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Click an object to see it; double-click or Place puts it in the drawing.",
                                    )
                                    .weak(),
                                )
                                .truncate(),
                            ),
                        };
                        ui.ctx().data_mut(|d| match &selected {
                            Some(s) => {
                                d.insert_temp(sel_id, s.clone());
                            }
                            None => d.remove::<String>(sel_id),
                        });
                        if let Some(i) = show_page {
                            // keep the window open; show the page in the drawing window
                            let cmd = format!("xcircuit::library {} goto", i + 1);
                            then = Some(Box::new(move |c: &mut Core| {
                                if let Err(e) = c.eval(&cmd) {
                                    c.status = e;
                                }
                                c.focus_main = true;
                            }));
                        }
                        if let Some(n) = place {
                            then = Some(Box::new(move |c: &mut Core| {
                                if let Err(e) = c.place(&n) {
                                    c.status = e;
                                }
                            }));
                            o = Outcome::Close;
                        }
                        o
                    }
                    Dialog::Params(pd) => params_ui(ui, core, pd),
                    Dialog::WriteAll(pages) => {
                        if pages.is_empty() {
                            ui.label("No page has unsaved changes.");
                        }
                        for p in pages.iter() {
                            ui.label(p);
                        }
                        let mut o = Outcome::Keep;
                        ui.horizontal(|ui| {
                            if ui.button("Write").clicked() {
                                let mut s = String::new();
                                for p in pages.iter() {
                                    if let Some(n) = p.split(':').next() {
                                        s.push_str(&format!("xcircuit::page {} save\n", n.trim()));
                                    }
                                }
                                o = Outcome::Run(s);
                            }
                            if ui.button("Cancel").clicked() {
                                o = Outcome::Close;
                            }
                        });
                        o
                    }
                };
            },
        );
        if let Some(f) = then {
            f(core);
        }
        if !open && matches!(d, Dialog::Special(_)) {
            // closing the chooser answers it without a character
            outcome = Outcome::Run("xcircuit::label insert special 0".into());
        }
        match outcome {
            Outcome::Keep if open => keep.push(d),
            Outcome::Keep | Outcome::Close => {}
            Outcome::Run(_) | Outcome::RunOverPage(_) => {
                let r = match outcome {
                    Outcome::RunOverPage(tcl) => core.run_over_page(&tcl),
                    // these print their results in the console: show it
                    Outcome::Run(tcl)
                        if ["simulate ", "loadpdk "].iter().any(|c| tcl.starts_with(c))
                            || tcl == "renumber" =>
                    {
                        core.run_in_console(&tcl);
                        Ok(String::new())
                    }
                    Outcome::Run(tcl) => core.eval(&tcl),
                    _ => Ok(String::new()),
                };
                let stay = matches!(d, Dialog::Prompt(_) | Dialog::Params(_));
                match r {
                    Ok(_) if !stay => {}
                    Ok(_) => {
                        match &mut d {
                            Dialog::Params(p) => p.error.clear(),
                            Dialog::Prompt(p) => p.error.clear(),
                            _ => {}
                        }
                        keep.push(d)
                    }
                    Err(e) => {
                        match &mut d {
                            Dialog::File(f) => f.error = e.clone(),
                            Dialog::Prompt(p) => p.error = e.clone(),
                            Dialog::Params(p) => p.error = e.clone(),
                            Dialog::Special(p) => p.error = e.clone(),
                            Dialog::Unsaved(p) => p.error = e.clone(),
                            _ => {}
                        }
                        core.status = e;
                        keep.push(d);
                    }
                }
            }
        }
    }
    // dialogs opened while these were drawn come after them
    keep.append(&mut core.dialogs);
    // one special-character chooser (it may be reopened while the others ran Tcl)
    let mut seen = false;
    keep.retain(|d| {
        if matches!(d, Dialog::Special(_)) {
            let first = !seen;
            seen = true;
            first
        } else {
            true
        }
    });
    core.dialogs = keep;
}

fn params_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut ParamsDlg) -> Outcome {
    let list: ParamList = core.param_list();
    let fwd = if list.forward { " -forward" } else { "" };
    let mut o = Outcome::Keep;
    ui.heading(if list.object.is_empty() {
        "Parameters".to_string()
    } else {
        format!("Parameters of {}", list.object)
    });
    if list.forward {
        ui.label("Values of the selected instance (defaults: the object's values).");
    } else {
        ui.label("Default values of the current object.");
    }
    let text_mode = matches!(core.mode, 8 | 11 | 16);
    egui::ScrollArea::vertical()
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("rxc-params").striped(true).show(ui, |ui| {
                ui.strong("Key");
                ui.strong("Type");
                ui.strong("Value");
                ui.strong("Default");
                ui.end_row();
                if list.rows.is_empty() {
                    ui.label("(none)");
                    ui.end_row();
                }
                for r in &list.rows {
                    let sel = d.key == r.key;
                    let kr = ui.selectable_label(sel, &r.key);
                    if kr.clicked() {
                        d.key = r.key.clone();
                        d.value = r.verbatim.clone();
                        // in a text mode, a key inserts the parameter into the label
                        if text_mode {
                            o = Outcome::Run(format!(
                                "xcircuit::label insert parameter {}",
                                tcl_quote(&r.key)
                            ));
                        }
                    }
                    ui.label(&r.kind);
                    let v = if r.instance_value {
                        egui::RichText::new(&r.value).strong()
                    } else {
                        egui::RichText::new(&r.value)
                    };
                    if ui.selectable_label(sel, v).clicked() {
                        d.key = r.key.clone();
                        d.value = r.verbatim.clone();
                    }
                    ui.label(&r.default);
                    ui.end_row();
                }
            });
        });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(if d.key.is_empty() {
            "Edit value:".to_string()
        } else {
            format!("Edit value of {}:", d.key)
        });
        let r = ui.text_edit_singleline(&mut d.value);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button("Apply").clicked() || enter) && !d.key.is_empty() {
            o = Outcome::Run(format!(
                "xcircuit::parameter set {} {}{fwd}",
                tcl_quote(&d.key),
                tcl_quote(&d.value)
            ));
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("rxc-param-type")
            .selected_text(d.new_type.clone())
            .show_ui(ui, |ui| {
                for t in ["substring", "numeric", "expression"] {
                    ui.selectable_value(&mut d.new_type, t.to_string(), t);
                }
            });
        ui.label("Name:");
        ui.add(egui::TextEdit::singleline(&mut d.new_name).desired_width(90.0));
        ui.label("Default:");
        ui.add(egui::TextEdit::singleline(&mut d.new_value).desired_width(110.0));
        if ui.button("New").clicked() && !d.new_name.is_empty() {
            o = Outcome::Run(format!(
                "xcircuit::parameter make {} {} {}{fwd}",
                d.new_type,
                tcl_quote(&d.new_name),
                tcl_quote(&d.new_value)
            ));
        }
    });
    if !d.error.is_empty() {
        ui.colored_label(egui::Color32::RED, &d.error);
    }
    ui.horizontal(|ui| {
        ui.menu_button("Delete...", |ui| {
            if list.rows.is_empty() {
                ui.label("(no parameters)");
            }
            for r in &list.rows {
                if ui.button(&r.key).clicked() {
                    o = Outcome::Run(format!(
                        "xcircuit::parameter delete {}{fwd}",
                        tcl_quote(&r.key)
                    ));
                    ui.close();
                }
            }
        });
        if ui.button("Dismiss").clicked() {
            o = Outcome::Close;
        }
    });
    o
}

fn unsaved_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut UnsavedDlg) -> Outcome {
    let what = match d.pending {
        Pending::Quit => "Quit anyway?",
        Pending::Run(_) => "Load over it anyway?",
    };
    ui.label(format!("Unsaved changes in: {}", d.names.join(", ")));
    ui.label(what);
    if !d.error.is_empty() {
        ui.colored_label(egui::Color32::RED, &d.error);
    }
    let mut o = Outcome::Keep;
    ui.horizontal(|ui| {
        if ui.button("Save").clicked() {
            match core.save_changes() {
                Ok(true) => {
                    if let Err(e) = core.finish_pending(&d.pending) {
                        core.status = e;
                    }
                    o = Outcome::Close;
                }
                Ok(false) => o = Outcome::Close,
                Err(e) => d.error = e,
            }
        }
        if ui.button("Discard").clicked() {
            if let Err(e) = core.finish_pending(&d.pending) {
                core.status = e;
            }
            o = Outcome::Close;
        }
        if ui.button("Cancel").clicked() {
            o = Outcome::Close;
        }
    });
    o
}

fn special_ui(ui: &mut egui::Ui, d: &mut SpecialDlg) -> Outcome {
    ui.label(format!("Font {}: click a character to insert it.", d.name));
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique(("rxc-special", d.font));
    let tex = ctx.data(|m| m.get_temp::<egui::TextureHandle>(id));
    let tex = match tex {
        Some(t) => t,
        None => {
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [d.atlas.width as usize, d.atlas.height as usize],
                &d.atlas.data,
            );
            let t = ctx.load_texture(
                format!("special-{}", d.font),
                ci,
                egui::TextureOptions::LINEAR,
            );
            ctx.data_mut(|m| m.insert_temp(id, t.clone()));
            t
        }
    };
    let size = egui::vec2(d.atlas.width as f32, d.atlas.height as f32);
    let r = ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::click()));
    let mut o = Outcome::Keep;
    let cell = |p: egui::Pos2| -> Option<usize> {
        let x = ((p.x - r.rect.min.x) / CELL as f32).floor();
        let y = ((p.y - r.rect.min.y) / CELL as f32).floor();
        if !(0.0..16.0).contains(&x) || !(0.0..16.0).contains(&y) {
            return None;
        }
        Some(y as usize * 16 + x as usize)
    };
    let present = |c: &usize| d.present.get(*c).copied().unwrap_or(false);
    if let Some(c) = r.hover_pos().and_then(cell).filter(present) {
        ui.painter().rect_stroke(
            egui::Rect::from_min_size(
                r.rect.min + egui::vec2((c % 16) as f32, (c / 16) as f32) * CELL as f32,
                egui::Vec2::splat(CELL as f32),
            ),
            0.0,
            egui::Stroke::new(1.5, egui::Color32::from_rgb(0, 160, 0)),
            egui::StrokeKind::Inside,
        );
        ui.label(format!("code {c} (0x{c:02x}, \\{c:03o})"));
    } else {
        ui.label(" ");
    }
    if r.clicked() {
        if let Some(c) = r.interact_pointer_pos().and_then(cell) {
            if c > 0 && d.present.get(c).copied().unwrap_or(false) {
                o = Outcome::Run(format!("xcircuit::label insert special {c}"));
            }
        }
    }
    if !d.error.is_empty() {
        ui.colored_label(egui::Color32::RED, &d.error);
    }
    if ui.button("Cancel").clicked() {
        o = Outcome::Run("xcircuit::label insert special 0".into());
    }
    o
}

/// Whether a glyph object is a font's placeholder for undefined codes (`Hv::nullchar`,
/// `Tm::nullchar`, ... in XCircuit's font files).
fn is_nullchar(name: &str) -> bool {
    name.rsplit("::").next() == Some("nullchar")
}

/// The special-character chooser for font `font` (`dospecial`): its glyphs drawn in a
/// 16 x 16 grid. Answered with `label insert special N` (0: no character).
// Ported from xcircuit src/text.c (dospecial) and src/fontfile.c (the font catalog)
pub fn special(core: &mut Core, font: usize) -> Dialog {
    let n = CELL * 16;
    let mut atlas = rxc_render::Image::new(n, n, [255, 255, 255, 255]);
    let mut present = vec![false; 256];
    let mut name = String::new();
    let rxc_script::Script { interp, engine, .. } = &mut core.script;
    if let Ok(mut e) = engine.try_borrow_mut() {
        let glyphs: Vec<Option<rxc_model::ObjId>> = e
            .doc
            .fonts
            .get(font)
            .map(|f| f.encoding.clone())
            .unwrap_or_default();
        name = e
            .doc
            .fonts
            .get(font)
            .map(|f| f.psname.clone())
            .unwrap_or_default();
        // one scale for the whole font: the largest glyph fits a cell
        let mut big = 1.0f32;
        let mut low = 0.0f32;
        for g in glyphs.iter().flatten() {
            if let Some(o) = e.doc.obj(*g).filter(|o| !is_nullchar(&o.name)) {
                let b = o.bbox;
                big = big.max(b.width as f32).max(b.height as f32);
                low = low.min(b.lowerleft.y as f32);
            }
        }
        let s = (CELL as f32 - 6.0) / big;
        let mut ev = InterpEval(interp);
        for (c, g) in glyphs.iter().enumerate().take(256) {
            let Some(g) = g else { continue };
            let Some(b) = e.doc.obj(*g).map(|o| o.bbox) else {
                continue;
            };
            // codes the font does not define map to its `nullchar` glyph (a box):
            // leave those cells empty and not clickable
            if is_nullchar(e.doc.name(*g)) {
                continue;
            }
            if let Some(p) = present.get_mut(c) {
                *p = true;
            }
            let inst = rxc_engine::library::page_instance(*g);
            let x0 = b.lowerleft.x as f32 - (CELL as f32 / s - b.width as f32) / 2.0;
            let m = rxc_render::view_matrix(s, x0, low - 3.0 / s, CELL as f32);
            let img =
                rxc_render::render_instance_view(&mut e.doc, &mut ev, &inst, 1.0, &m, CELL, CELL);
            let (cx, cy) = ((c as u32 % 16) * CELL, (c as u32 / 16) * CELL);
            for y in 0..CELL.min(img.height) {
                for x in 0..CELL.min(img.width) {
                    let si = ((y * img.width + x) * 4) as usize;
                    let di = (((cy + y) * n + cx + x) * 4) as usize;
                    if let (Some(src), Some(dst)) =
                        (img.data.get(si..si + 4), atlas.data.get_mut(di..di + 4))
                    {
                        dst.copy_from_slice(src);
                    }
                }
            }
        }
        e.doc.log.clear();
    }
    // the grid lines; cells without a glyph are grayed
    for c in 0..256u32 {
        let (cx, cy) = ((c % 16) * CELL, (c / 16) * CELL);
        let empty = !present.get(c as usize).copied().unwrap_or(false);
        for y in 0..CELL {
            for x in 0..CELL {
                let edge = x == CELL - 1 || y == CELL - 1;
                if !(edge || empty) {
                    continue;
                }
                let di = (((cy + y) * n + cx + x) * 4) as usize;
                if let Some(dst) = atlas.data.get_mut(di..di + 4) {
                    dst.copy_from_slice(if edge {
                        &[190, 190, 190, 255]
                    } else {
                        &[235, 235, 235, 255]
                    });
                }
            }
        }
    }
    Dialog::Special(SpecialDlg {
        font,
        name,
        atlas: Arc::new(atlas),
        present,
        error: String::new(),
    })
}

/// Tools of the library manager.
impl Core {
    /// Place an instance of library object `name` (it follows the pointer until a
    /// click), on the page (leaving a library page first).
    pub fn place(&mut self, name: &str) -> Result<String, String> {
        let on_lib = self
            .script
            .engine
            .try_borrow()
            .map(|e| matches!(e.top, rxc_engine::InstRef::LibPage(_)))
            .unwrap_or(false);
        if on_lib {
            self.eval("xcircuit::page [xcircuit::page]")?;
        }
        // start in the middle of the view: the pointer is in the Library Manager window,
        // and its last canvas position is usually at the drawing's edge
        self.pointer = None;
        let r = self.start_tool(&Tool::Place {
            name: name.to_string(),
            copy: false,
        });
        // bring the drawing to the front so the next click places the object
        self.focus_main = true;
        r
    }
}
