// SPDX-License-Identifier: MIT
//! The window's state without the window: the shared Tcl interpreter and engine, the
//! view, messages, the console and open dialogs. Everything the window does goes
//! through here as an engine command, a tool event or Tcl, so it is undoable (D6) and
//! can be driven headless (the tests do).

use crate::console::Console;
use crate::dialogs::{self, Dialog};
use crate::menus::{self, Action};
use crate::view::{URect, View};
use crate::{keyfile, rcfile};
use rxc_engine::tools::{Preview, Tool, ToolEvent, ToolResult, UiRequest, PRESSTIME_MS};
use rxc_engine::{Engine, Env, InstRef};
use rxc_model::{CM, DEC_INCH, SELECTCOLOR};
use rxc_render::{render_editor_view, view_matrix, Image, PinMarks};
use rxc_script::{InterpEval, Script};
use rxc_tcl::{Interp, TclError};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The color of highlighted nets and of the text cursor (`AUXCOLOR`).
pub const AUXCOLOR: i32 = 8;

/// Most console/output text kept.
const MAX_OUTPUT: usize = 1 << 20;

/// A window action requested by a menu, a Tcl command or an engine function.
#[derive(Clone, Debug, PartialEq)]
pub enum UiCmd {
    /// Show or hide the toolbar (Options > Toolbar > Hidden).
    ToggleToolbar,
    /// Show the toolbar on the left (`true`) or right, and keep that side
    /// (Options > Toolbar).
    ToolbarSide(bool),
    /// Keep the number of undo steps that is set now (Options > Undo Steps).
    SaveUndoLimit,
    /// Draw the grid as dots (true) or lines (false).
    GridStyle(bool),
    /// Open another Rxcircuit window (a new process: XCircuit's File > New Window).
    NewWindow,
    /// The MCP server of this window (XCircuit's File > XCircuit MCP).
    McpInfo,
    /// `history`: list the commands typed in the console.
    History,
    /// `history save`: the console's text, or only its commands, to a file.
    SaveHistory {
        path: PathBuf,
        commands: bool,
        force: bool,
    },
    /// Toggle XCircuit's 2-button mouse bindings (`xcircuit -2`).
    TwoButtonMouse,
    /// Multiply the scale (about the canvas center).
    Zoom(f64),
    ZoomIn,
    ZoomOut,
    /// Zoom to the drawing (`zoom view`).
    Fit,
    /// Center the view on a user point.
    CenterOn(f64, f64),
    /// Move the view by a fraction of the window (`pan left` etc.).
    PanFraction(f64, f64),
    Redraw,
    /// Open the dialog of an XCircuit `prompt...` procedure, with its arguments.
    Prompt(String, Vec<String>),
    Console,
    /// The shell terminal window (File > Terminal > Shell).
    Terminal,
    Help,
    /// About Rxcircuit.
    About,
    /// The searchable list of menu entries and Tcl commands.
    Catalog,
    /// Draw this tutorial circuit (`runtime/lib/tutorials`).
    Tutorial(&'static str),
    /// Run this command in the console, as if it was typed there.
    InConsole(&'static str),
    /// Stop the simulation.
    StopSimulation,
    SimulatorSettings,
    /// Load a PDK's symbols: from PDK_ROOT, or ask for the folder.
    LoadPdk,
    /// Show what renumbering changes, and ask.
    Renumber,
    KeyHelp,
    LibraryManager,
    PageDirectory,
    LibraryDirectory,
    /// Show (true), hide (false) the toolbar.
    Toolbar(bool),
    /// Quit now (`quitnocheck`).
    Quit,
    /// Quit, asking first if there are unsaved changes (`quitcheck`).
    QuitCheck,
    /// The special-character chooser (`dospecial`).
    Special,
}

type Queue = Rc<RefCell<Vec<UiCmd>>>;

/// The core of the window.
pub struct Core {
    pub script: Script,
    queue: Queue,
    out: Rc<RefCell<String>>,
    pub view: View,
    /// Canvas size in points.
    pub canvas: (f64, f64),
    /// The status line (last engine message).
    pub status: String,
    pub console: Console,
    /// The shell terminal window.
    pub terminal: crate::terminal::TerminalPanel,
    pub dialogs: Vec<Dialog>,
    pub preview: Preview,
    pub mode: usize,
    /// Increases whenever the drawing may have changed (the canvas re-renders).
    pub generation: u64,
    /// The text button's label type (`XCWinOps(labeltype)`).
    pub labeltype: Tool,
    /// The rotate buttons' amount (`XCWinOps(rotateamount)`).
    pub rotateamount: i16,
    pub show_toolbar: bool,
    /// The toolbar is on the left ([`crate::rcfile`]).
    pub toolbar_left: bool,
    /// The startup file ([`crate::rcfile`]); `None`: none is used.
    pub rcfile: Option<std::path::PathBuf>,
    /// Its errors, as "line N: message".
    pub rc_errors: Vec<String>,
    /// The key bindings after the startup file: what the key-binding file is applied to.
    pub rc_bindings: Option<rxc_engine::keys::KeyBindings>,
    pub quit: bool,
    /// Move the pointer here (user coordinates), from the last event.
    pub warp: Option<(f64, f64)>,
    /// Pointer in user coordinates.
    pub pointer: Option<(f64, f64)>,
    /// Bring the main window to the front (e.g. after picking an object in the Library
    /// Manager window); cleared by the window once done.
    pub focus_main: bool,
    /// The MCP server of this window ([`crate::mcp`]).
    pub mcp: crate::mcp::Panel,
    /// While a client's call runs: what is printed, for its reply.
    pub(crate) heard: Option<String>,
    /// The user's key-binding file ([`crate::keyfile`]); `None`: none is used.
    pub keyfile: Option<std::path::PathBuf>,
    /// Errors of the last load of the key-binding file ("line 3: ...").
    pub keyfile_errors: Vec<String>,
    /// The file's text as last loaded or written (to see hand edits).
    pub keyfile_seen: Option<String>,
    press: Option<Instant>,
    views: HashMap<InstRef, View>,
    top: Option<InstRef>,
}

fn push(q: &Queue, c: UiCmd) -> Result<String, TclError> {
    q.borrow_mut().push(c);
    Ok(String::new())
}

/// Quote a word for Tcl (as `list` does).
pub fn tcl_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:+,=@%~".contains(c));
    if plain {
        return s.to_string();
    }
    let mut depth = 0i32;
    let mut ok = !s.ends_with('\\');
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    ok = false;
                }
            }
            '\\' => ok = false,
            _ => {}
        }
    }
    if ok && depth == 0 {
        return format!("{{{s}}}");
    }
    let mut o = String::new();
    for c in s.chars() {
        if "{}[]$\"\\; \t\n".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

impl Core {
    /// A new window core after XCircuit's startup; loads `file` if given.
    pub fn new(env: Env, file: Option<&str>) -> Core {
        let mut engine = Engine::new(env);
        // The window's select color (XCircuit's default "Gold3" resource, BGR pixel; batch mode
        // leaves the fixed colors unset).
        if let Some(c) = engine.doc.colors.get_mut(SELECTCOLOR as usize) {
            if c.pixel == 0 {
                *c = rxc_model::ColorEntry::from_pixel(0x00adcd);
            }
        }
        // the highlight and text-cursor color (`auxcolor` resource "Green3")
        if let Some(c) = engine.doc.colors.get_mut(AUXCOLOR as usize) {
            if c.pixel == 0 {
                *c = rxc_model::ColorEntry::from_pixel(0x00cd00);
            }
        }
        // pins and info labels have their own colors (the C resources `localpincolor`
        // "Red", `globalpincolor` "Orange2", `infolabelcolor` "SeaGreen", ...), which are
        // in the color list too
        use rxc_model::consts::*;
        for (index, pixel) in [
            (LOCALPINCOLOR, 0x0000ff),
            (GLOBALPINCOLOR, 0x009aee),
            (INFOLABELCOLOR, 0x578b2e),
            (RATSNESTCOLOR, 0x2b5a8b),
            (BBOXCOLOR, 0x2fffad),
            (FIXEDBBOXCOLOR, 0xcbc0ff),
            (CLIPMASKCOLOR, 0xe6e0b0),
        ] {
            if let Some(c) = engine.doc.colors.get_mut(index as usize) {
                if c.pixel == 0 {
                    *c = rxc_model::ColorEntry::from_pixel(pixel);
                }
            }
            if index != CLIPMASKCOLOR {
                engine.doc.add_color_pixel(pixel);
            }
        }
        // a window has a size: library pages are laid out in rows (`composelib`)
        engine.window_size = Some((800.0, 600.0));
        // Mac trackpads and mice have no middle button: XCircuit's `-2` bindings
        if cfg!(target_os = "macos") {
            engine.set_two_button_mouse(true);
        }
        let mut script = Script::new(engine);
        // what loading the startup fonts and libraries reports is not news in the console,
        // problems are
        if let Ok(mut e) = script.engine.try_borrow_mut() {
            e.doc
                .log
                .retain(|m| m.contains("Error") || m.contains("Warn"));
        }
        let out = Rc::new(RefCell::new(String::new()));
        let queue: Queue = Rc::new(RefCell::new(Vec::new()));
        install_window_commands(&mut script.interp, &queue, script.engine.clone());
        // simulations run beside the window; only the startup file sets the simulator
        script.sim.background.set(true);
        *script.sim.rc.borrow_mut() = None;
        *script.sim.folder.borrow_mut() = rcfile::home().map(|h| h.join("rxcircuit-sim"));
        let mut c = Core {
            script,
            queue,
            out,
            view: View::default(),
            canvas: (800.0, 600.0),
            status: String::new(),
            console: Console::default(),
            terminal: crate::terminal::TerminalPanel::default(),
            dialogs: Vec::new(),
            preview: Preview::default(),
            mode: 0,
            generation: 1,
            labeltype: Tool::Text,
            rotateamount: 15,
            show_toolbar: true,
            toolbar_left: false,
            rcfile: None,
            rc_errors: Vec::new(),
            rc_bindings: None,
            quit: false,
            warp: None,
            pointer: None,
            focus_main: false,
            mcp: crate::mcp::Panel::default(),
            heard: None,
            keyfile: None,
            keyfile_errors: Vec::new(),
            keyfile_seen: None,
            press: None,
            views: HashMap::new(),
            top: None,
        };
        c.catch_output();
        // Bind the left button to selection (`xcircuit::button1action` is not run at
        // startup in the C program either: Button1 does "Select" by default).
        match file {
            Some(f) => c.load_file(f),
            None => c.sync_view(true),
        }
        c
    }

    /// Printed output goes to [`Core::collect`].
    pub(crate) fn catch_output(&mut self) {
        let sink = self.out.clone();
        let interp = &mut self.script.interp;
        interp.set_output(Box::new(move |_c: &str, t: &str| {
            let mut o = sink.borrow_mut();
            if o.len() < MAX_OUTPUT {
                o.push_str(t);
            }
        }));
    }

    /// What a launch does after XCircuit's defaults: the startup file, the key-binding
    /// file, then the drawing. A startup error stays in the status bar.
    pub fn start_up(&mut self, create: bool, file: Option<&str>) {
        self.load_rcfile(create);
        self.load_keyfile();
        if let Some(f) = file {
            self.load_file(f);
        }
        if let (Some(path), Some(first)) = (&self.rcfile, self.rc_errors.first()) {
            self.status = format!("{}: {first}", path.display());
        }
    }

    /// Load the drawing the window was started with.
    pub fn load_file(&mut self, f: &str) {
        if let Err(e) = self.call(&["xcircuit::page", "load", f]) {
            self.status = format!("{f}: {e}");
        }
        self.sync_view(true);
    }

    /// Run the startup file, each command on its own (an error is reported with its
    /// line and the rest still runs). With `create`, a missing file is first written
    /// with the settings explained. Call before [`Core::load_keyfile`].
    pub fn load_rcfile(&mut self, create: bool) {
        self.rc_errors.clear();
        let Some(path) = self.rcfile.clone() else {
            return;
        };
        *self.script.sim.rc.borrow_mut() = Some(path.clone());
        let text = match keyfile::read(&path) {
            Ok(Some(t)) => t,
            Ok(None) if create => {
                let keys = self.keyfile.as_ref().map(|p| p.display().to_string());
                let t = rcfile::template(&keys.unwrap_or_default());
                if let Err(e) = keyfile::write_atomic(&path, &t) {
                    self.status = e;
                }
                t
            }
            Ok(None) => return,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        // the startup file's own two commands, for as long as it runs
        let settings: Rc<RefCell<(Option<bool>, Option<String>)>> = Rc::default();
        let s = settings.clone();
        self.script.interp.register(
            "toolbar",
            Rc::new(move |_i: &mut Interp, a: &[String]| {
                let side = match a {
                    [_, side] if side == "left" => true,
                    [_, side] if side == "right" => false,
                    _ => return Err(TclError::msg("toolbar: must be left or right")),
                };
                s.borrow_mut().0 = Some(side);
                Ok(String::new())
            }),
        );
        let s = settings.clone();
        self.script.interp.register(
            "keybindings",
            Rc::new(move |_i: &mut Interp, a: &[String]| match a {
                [_, file] => {
                    s.borrow_mut().1 = Some(file.clone());
                    Ok(String::new())
                }
                _ => Err(TclError::msg("usage: keybindings <file>")),
            }),
        );
        let mut errors = Vec::new();
        for (line, cmd) in keyfile::commands(&text) {
            // a setting, not Tcl (its path has backslashes): read at each run
            if rxc_script::sim::simulator_line(&cmd).is_some() {
                continue;
            }
            if let Err(e) = self.script.interp.eval_global(&cmd) {
                errors.push(format!("line {line}: {}", e.message().trim_end()));
            }
        }
        for name in ["toolbar", "keybindings"] {
            let _ = self.script.interp.take_native(name);
        }
        let (side, keys) = settings.borrow().clone();
        self.toolbar_left = side.unwrap_or(false);
        if let Some(k) = keys {
            self.keyfile = Some(rcfile::resolve(&k, &path));
        }
        self.run_queue();
        self.collect();
        self.rc_bindings = Some(self.current_bindings());
        if let Some(first) = errors.first() {
            self.status = format!("{}: {first}", path.display());
            self.console
                .output(&format!("{}:\n{}\n", path.display(), errors.join("\n")));
        }
        self.rc_errors = errors;
    }

    /// Put the toolbar on a side and write that to the startup file.
    fn set_toolbar_side(&mut self, left: bool) {
        self.show_toolbar = true;
        self.toolbar_left = left;
        self.change_rcfile(|old| rcfile::with_toolbar(old, left));
    }

    /// Write the number of undo steps to the startup file.
    fn save_undo_limit(&mut self) {
        let Ok(n) = self.script.engine.try_borrow().map(|e| e.undo_limit()) else {
            return;
        };
        self.change_rcfile(|old| rcfile::with_undo_limit(old, n));
    }

    fn change_rcfile(&mut self, change: impl FnOnce(&str) -> String) {
        let Some(path) = self.rcfile.clone() else {
            return;
        };
        let saved = keyfile::read(&path).and_then(|old| {
            keyfile::write_atomic(&path, &change(old.as_deref().unwrap_or_default()))
        });
        if let Err(e) = saved {
            self.status = e;
        }
    }

    // ------------------------------------------------------------------ commands

    /// Evaluate Tcl in the shared interpreter, then carry out window requests and
    /// collect messages. Console and menu scripts come here.
    pub fn eval(&mut self, tcl: &str) -> Result<String, String> {
        let r = self.script.eval(tcl);
        self.after(r)
    }

    /// Call one command with separate words (file names are never parsed as Tcl).
    pub fn call(&mut self, words: &[&str]) -> Result<String, String> {
        let w: Vec<String> = words.iter().map(|s| s.to_string()).collect();
        let r = self.script.interp.call(&w);
        self.after(r)
    }

    fn after(&mut self, r: Result<String, TclError>) -> Result<String, String> {
        let r = match r {
            Ok(v) => Ok(v),
            // `exit` asks about unsaved changes, as `quit` does
            Err(TclError::Exit(_)) => {
                self.ui_cmd(UiCmd::QuitCheck);
                Ok(String::new())
            }
            Err(e) => Err(e.message()),
        };
        self.settle();
        r
    }

    /// After a script or a client's call: carry out window requests, collect messages,
    /// follow the engine's state.
    pub(crate) fn settle(&mut self) {
        self.generation += 1;
        self.collect();
        self.run_queue();
        self.sync_view(false);
        if let Ok(mut e) = self.script.engine.try_borrow_mut() {
            self.mode = e.eventmode;
            let mut ev = InterpEval(&mut self.script.interp);
            self.preview = e.tool_preview(&mut ev);
        }
        // functions run from Tcl (`xcircuit::action`) leave their window requests here
        let reqs = self
            .script
            .engine
            .try_borrow_mut()
            .map(|mut e| std::mem::take(&mut e.ui_requests))
            .unwrap_or_default();
        for q in reqs {
            self.request(q);
        }
        self.sync_special();
    }

    /// Keep the special-character chooser open exactly while the engine waits for its
    /// answer (`Engine::special_pending`).
    pub fn sync_special(&mut self) {
        let pending = self
            .script
            .engine
            .try_borrow()
            .ok()
            .and_then(|e| e.special_pending());
        let open = self.dialogs.iter().any(|d| matches!(d, Dialog::Special(_)));
        match pending {
            Some(f) if !open => {
                let d = dialogs::special(self, f.max(0) as usize);
                self.open(d);
            }
            None if open => self.dialogs.retain(|d| !matches!(d, Dialog::Special(_))),
            _ => {}
        }
    }

    /// Engine messages and printed output since the last call: to the console, the last
    /// message to the status line.
    fn collect(&mut self) {
        let out = std::mem::take(&mut *self.out.borrow_mut());
        if !out.is_empty() {
            if let Some(h) = &mut self.heard {
                h.push_str(&out);
            }
            self.console.output(&out);
        }
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return;
        };
        let log = std::mem::take(&mut e.doc.log);
        drop(e);
        for m in log {
            let m = m.trim_end().to_string();
            if m.is_empty() {
                continue;
            }
            self.console.message(&m);
            if let Some(h) = &mut self.heard {
                h.push_str(&m);
                h.push('\n');
            }
            self.status = m;
        }
    }

    fn run_queue(&mut self) {
        for _ in 0..64 {
            let cmds = std::mem::take(&mut *self.queue.borrow_mut());
            if cmds.is_empty() {
                break;
            }
            // the script may have changed the page: its zoom is for the new one
            self.sync_view(false);
            for c in cmds {
                self.ui_cmd(c);
            }
        }
    }

    /// Carry out a window action.
    pub fn ui_cmd(&mut self, c: UiCmd) {
        let (w, h) = self.canvas;
        match c {
            UiCmd::Zoom(f) => self.view.zoom_about(f, w / 2.0, h / 2.0, h),
            UiCmd::ZoomIn => {
                let f = self.zoomfactor();
                self.view.zoom_about(f, w / 2.0, h / 2.0, h)
            }
            UiCmd::ZoomOut => {
                let f = 1.0 / self.zoomfactor();
                self.view.zoom_about(f, w / 2.0, h / 2.0, h)
            }
            UiCmd::Fit => self.fit(),
            UiCmd::CenterOn(x, y) => self.view.center_on(x, y, w, h),
            UiCmd::PanFraction(fx, fy) => {
                let s = self.view.scale;
                self.view.pan(fx * w / s, fy * h / s)
            }
            UiCmd::Redraw => {}
            UiCmd::Prompt(name, args) => {
                let d = dialogs::for_prompt(self, &name, &args);
                self.open(d);
            }
            UiCmd::Console => self.console.raise(),
            UiCmd::History => self.console.list_history(),
            UiCmd::SaveHistory {
                path,
                commands,
                force,
            } => self.console.save_history(&path, commands, force),
            UiCmd::Terminal => self.terminal.open = true,
            UiCmd::Help => self.open(Dialog::Help),
            UiCmd::About => self.open(Dialog::About),
            UiCmd::Catalog => {
                let d = crate::about::catalog(self);
                self.open(Dialog::Catalog(d));
            }
            UiCmd::Tutorial(name) => self.tutorial(name),
            UiCmd::InConsole(cmd) => self.run_in_console(cmd),
            UiCmd::StopSimulation => self.stop_simulation(),
            UiCmd::Renumber => match self.number_changes() {
                Ok(c) => self.open(Dialog::Renumber(c)),
                Err(e) => self.status = e,
            },
            UiCmd::LoadPdk => {
                if rxc_script::pdk::is_known() {
                    self.run_in_console("loadpdk");
                } else {
                    self.ui_cmd(UiCmd::Prompt("promptloadpdk".into(), Vec::new()));
                }
            }
            UiCmd::SimulatorSettings => {
                let d = crate::simulate::settings(self);
                self.open(Dialog::Simulator(d));
            }
            UiCmd::McpInfo => self.open(Dialog::Mcp),
            UiCmd::NewWindow => {
                // tests must not start processes
                if cfg!(test) {
                    self.status = "new window: would start another Rxcircuit".into();
                } else {
                    match std::env::current_exe() {
                        Ok(exe) => match std::process::Command::new(exe).arg("gui").spawn() {
                            Ok(_) => self.status = "opened a new Rxcircuit window".into(),
                            Err(e) => self.status = format!("cannot open a new window: {e}"),
                        },
                        Err(e) => self.status = format!("cannot open a new window: {e}"),
                    }
                }
            }
            UiCmd::GridStyle(dots) => {
                if let Ok(mut e) = self.script.engine.try_borrow_mut() {
                    e.settings.grid_dots = dots;
                }
                self.generation += 1;
            }
            UiCmd::TwoButtonMouse => {
                if let Ok(mut e) = self.script.engine.try_borrow_mut() {
                    let two = !e.keys.two_button_mouse();
                    e.set_two_button_mouse(two);
                    self.status = if two {
                        "2-button mouse: right button selects and finishes; BackSpace cancels"
                            .into()
                    } else {
                        "3-button mouse: middle button selects and finishes; right button cancels"
                            .into()
                    };
                }
            }
            UiCmd::KeyHelp => {
                // the file may have been edited by hand since it was read
                self.reload_keyfile_if_changed();
                let d = dialogs::key_help(self);
                self.open(d)
            }
            UiCmd::LibraryManager | UiCmd::LibraryDirectory => {
                // one library window; it starts at the library being viewed
                let lib = self
                    .script
                    .engine
                    .try_borrow()
                    .ok()
                    .and_then(|e| match e.top {
                        InstRef::LibPage(l) => Some(l),
                        _ => None,
                    })
                    .unwrap_or(0);
                self.open(Dialog::Library { lib })
            }
            UiCmd::PageDirectory => self.open(Dialog::Pages),
            UiCmd::Toolbar(b) => self.show_toolbar = b,
            UiCmd::ToggleToolbar => self.show_toolbar = !self.show_toolbar,
            UiCmd::ToolbarSide(left) => self.set_toolbar_side(left),
            UiCmd::SaveUndoLimit => self.save_undo_limit(),
            UiCmd::Quit => self.quit = true,
            UiCmd::QuitCheck => self.quitcheck(),
            UiCmd::Special => {
                let pending = self
                    .script
                    .engine
                    .try_borrow()
                    .ok()
                    .and_then(|e| e.special_pending());
                if pending.is_none() {
                    self.status = "Insert character: only while typing or editing a label".into();
                }
                self.sync_special();
            }
        }
        self.generation += 1;
    }

    /// Open a dialog (one of each kind).
    pub fn open(&mut self, d: Dialog) {
        self.dialogs
            .retain(|o| std::mem::discriminant(o) != std::mem::discriminant(&d));
        self.dialogs.push(d);
    }

    fn zoomfactor(&self) -> f64 {
        let f = self
            .script
            .engine
            .try_borrow()
            .map(|e| e.settings.zoomfactor as f64)
            .unwrap_or(1.5);
        if f.is_finite() && f > 1.0 {
            f
        } else {
            1.5
        }
    }

    /// Run a menu entry.
    pub fn run_menu(&mut self, path: &str) -> Result<String, String> {
        let entries = menus::entries_with(&self.font_menus());
        let canonical = menus::canonical_path(path);
        let path = canonical.as_str();
        let Some(e) = entries.iter().find(|e| e.path == path) else {
            return Err(format!("no menu entry \"{path}\""));
        };
        self.run_action(&e.action.clone())
    }

    /// Carry out a menu action.
    pub fn run_action(&mut self, a: &Action) -> Result<String, String> {
        match a {
            Action::Tcl(t) => self.eval(t),
            Action::Toolbar(b) => self.toolbar(b),
            Action::Rotate(n) => {
                self.rotateamount = n.unsigned_abs() as i16;
                self.toolbar(if *n < 0 { "ccw" } else { "cw" })
            }
            Action::Label(t) => {
                self.labeltype = t.clone();
                self.toolbar("t")
            }
            Action::Ui(c) => {
                self.ui_cmd(c.clone());
                Ok(String::new())
            }
            Action::Unsupported(why) => Err((*why).to_string()),
        }
    }

    fn selected(&self) -> usize {
        self.script
            .engine
            .try_borrow()
            .map(|e| e.sel.len())
            .unwrap_or(0)
    }

    /// Bind a tool to the left button (`xcircuit::button1action`).
    pub fn button1(&mut self, t: &Tool) -> Result<String, String> {
        let ok = self
            .script
            .engine
            .try_borrow_mut()
            .map(|mut e| e.set_button1(t))
            .unwrap_or(false);
        self.generation += 1;
        if ok {
            if let Some((f, _)) = t.function() {
                self.status = format!("Click: {f}");
            }
            Ok(String::new())
        } else {
            Err("the left button cannot do this".into())
        }
    }

    /// Start a tool at the pointer now (the C toolbar's action for a selection).
    pub fn start_tool(&mut self, t: &Tool) -> Result<String, String> {
        let (x, y) = self.pointer.unwrap_or_else(|| {
            let (w, h) = self.canvas;
            self.view.to_user(w / 2.0, h / 2.0, h)
        });
        let r = {
            let Ok(mut e) = self.script.engine.try_borrow_mut() else {
                return Err("busy".into());
            };
            let mut ev = InterpEval(&mut self.script.interp);
            e.tool_start(t, x, y, &mut ev)
        };
        let handled = r.handled;
        self.take_result(r);
        if handled {
            Ok(String::new())
        } else {
            Err(format!("{t:?} is not available now"))
        }
    }

    /// Press toolbar button `b<name>` (the `createtoolbar` actions).
    pub fn toolbar(&mut self, name: &str) -> Result<String, String> {
        let sel = self.selected();
        let rot = self.rotateamount;
        match name {
            "pn" => self.button1(&Tool::Pan),
            "w" => self.button1(&Tool::Wire),
            "b" => self.button1(&Tool::Box),
            "a" => self.button1(&Tool::Arc),
            "s" if sel > 0 => self.eval("spline make"),
            "s" => self.button1(&Tool::Spline),
            "t" => {
                let t = self.labeltype.clone();
                self.button1(&t)
            }
            "mv" if sel > 0 => self.start_tool(&Tool::Move),
            "mv" => self.button1(&Tool::Move),
            "cp" if sel > 0 => self.start_tool(&Tool::Copy),
            "cp" => self.button1(&Tool::Copy),
            "e" if sel == 1 => self.start_tool(&Tool::Edit),
            "e" => self.button1(&Tool::Edit),
            "d2" if sel > 0 => self.eval("delete selected"),
            "d2" => self.button1(&Tool::Delete),
            "cw" if sel > 0 => self.eval(&format!("rotate {rot}")),
            "cw" => self.button1(&Tool::Rotate(rot)),
            "ccw" if sel > 0 => self.eval(&format!("rotate -{rot}")),
            "ccw" => self.button1(&Tool::Rotate(-rot)),
            "fx" if sel > 0 => self.eval("flip horizontal"),
            "fx" => self.button1(&Tool::FlipX),
            "fy" if sel > 0 => self.eval("flip vertical"),
            "fy" => self.button1(&Tool::FlipY),
            "r" if sel > 0 => self.eval("xcircuit::promptelementsize"),
            "r" => self.button1(&Tool::Rescale),
            "pu2" if sel == 1 => self.eval("push selected"),
            "pu2" => Err("select one object instance to push into".into()),
            "po2" => self.eval("pop"),
            "mk" if sel > 0 => self.eval("xcircuit::promptmakeobject"),
            "mk" => Err("select the elements of the new object first".into()),
            "pz" if sel > 0 => self.eval("path join selected"),
            "pz" => self.button1(&Tool::Join),
            "uj" if sel == 1 => self.eval("path unjoin selected"),
            "uj" => self.button1(&Tool::Unjoin),
            // co, bd, fi, pm are popup menus in the window (see app.rs)
            "co" | "bd" | "fi" | "pm" => Ok(String::new()),
            "pa" => self.eval("xcircuit::prompteditparams"),
            "li" => self.eval("library next"),
            "yp" => {
                self.ui_cmd(UiCmd::LibraryDirectory);
                Ok(String::new())
            }
            "pl" => {
                self.ui_cmd(UiCmd::PageDirectory);
                Ok(String::new())
            }
            "z4" => self.eval("zoom 1.5; refresh"),
            "z5" => self.eval("zoom [expr {1 / 1.5}]; refresh"),
            "i" => self.eval("xcircuit::helpwindow"),
            _ => Err(format!("no toolbar button b{name}")),
        }
    }

    // ------------------------------------------------------------------ events

    /// Send a pointer or key event (user coordinates) to the engine's tools.
    pub fn event(&mut self, ev: ToolEvent) -> ToolResult {
        match &ev {
            ToolEvent::Press { x, y, .. } => {
                self.press = Some(Instant::now());
                self.pointer = Some((*x, *y));
            }
            ToolEvent::Release { x, y, .. } => {
                self.press = None;
                self.pointer = Some((*x, *y));
            }
            ToolEvent::Motion { x, y } => self.pointer = Some((*x, *y)),
            ToolEvent::Hold => self.press = None,
            _ => {}
        }
        let r = {
            let Ok(mut e) = self.script.engine.try_borrow_mut() else {
                return ToolResult {
                    handled: false,
                    mode: self.mode,
                    preview: self.preview.clone(),
                    warp: None,
                    requests: Vec::new(),
                    committed: false,
                };
            };
            e.tool_set_view_scale(self.view.scale as f32);
            let mut ev2 = InterpEval(&mut self.script.interp);
            e.tool_event(ev, &mut ev2)
        };
        self.take_result(r.clone());
        r
    }

    /// Time until the press timer fires, if a button is down.
    pub fn hold_due(&self) -> Option<Duration> {
        let t = self.press?;
        Some(Duration::from_millis(PRESSTIME_MS as u64).saturating_sub(t.elapsed()))
    }

    /// Send [`ToolEvent::Hold`] if the press timer has expired.
    pub fn poll_hold(&mut self) {
        if self.hold_due() == Some(Duration::ZERO) {
            self.event(ToolEvent::Hold);
        }
    }

    fn take_result(&mut self, r: ToolResult) {
        let changed = r.handled || r.committed || r.mode != self.mode || r.mode != 0;
        if changed || r.preview != self.preview {
            self.generation += 1;
        }
        self.mode = r.mode;
        self.preview = r.preview;
        self.warp = r.warp.map(|p| (p.x as f64, p.y as f64));
        self.collect();
        for q in r.requests {
            self.request(q);
        }
        self.run_queue();
        self.sync_view(false);
        self.sync_special();
    }

    /// Carry out a function the engine leaves to the window.
    pub fn request(&mut self, q: UiRequest) {
        let (_, h) = self.canvas;
        let f = self.zoomfactor();
        let at = self.view.to_canvas(q.at.x as f64, q.at.y as f64, h);
        let tcl = |s: &str| Some(s.to_string());
        let script = match q.function.as_str() {
            "Zoom In" => {
                self.view.zoom_about(f, at.0, at.1, h);
                None
            }
            "Zoom Out" => {
                self.view.zoom_about(1.0 / f, at.0, at.1, h);
                None
            }
            "View" => {
                self.fit();
                None
            }
            "Pan" => {
                match q.delta {
                    Some(d) => self.view.pan(d.x as f64, d.y as f64),
                    None => self.ui_cmd(UiCmd::CenterOn(q.at.x as f64, q.at.y as f64)),
                }
                None
            }
            "Redraw" | "Nothing" => None,
            "Page Directory" => {
                self.ui_cmd(UiCmd::PageDirectory);
                None
            }
            "Library Directory" => {
                self.ui_cmd(UiCmd::LibraryDirectory);
                None
            }
            "Next Library" => tcl("library next"),
            "Help" => tcl("xcircuit::helpwindow"),
            "Prompt" => {
                self.console.raise();
                None
            }
            "Write" => tcl("xcircuit::promptsavepage"),
            "Netlist" | "SPICE" => tcl("xcircuit::netlist write spice spc"),
            "SPICE Flat" => tcl("xcircuit::netlist write flatspice fspc"),
            "Sim" => tcl("xcircuit::netlist write flatsim sim"),
            "PCB" => tcl("xcircuit::netlist write pcb pcbnet"),
            "Exchange" => tcl("element exchange"),
            "Special" => {
                self.ui_cmd(UiCmd::Special);
                None
            }
            "Library Pop" | "Library Copy" | "Library Edit" => {
                self.catalog_op(&q.function, q.at.x as f64, q.at.y as f64);
                None
            }
            "Push" => tcl("push selected"),
            "Pop" => tcl("pop"),
            "Exit" => tcl("quit"),
            other => {
                self.status = format!("{other}: not available in Rxcircuit's window yet");
                None
            }
        };
        if let Some(s) = script {
            if let Err(e) = self.eval(&s) {
                self.status = e;
            }
        }
        self.generation += 1;
    }

    // ------------------------------------------------------------------ view

    /// The user bounding box of the current object.
    pub fn bbox(&mut self) -> Option<URect> {
        let Script { interp, engine, .. } = &mut self.script;
        let mut e = engine.try_borrow_mut().ok()?;
        let top = e.top;
        let mut i = e.instance(top)?;
        // recomputed: a library page composed since its last bbox (`composelib`) or an
        // edited object must not be fitted with a stale box
        let mut ev = InterpEval(interp);
        rxc_text::bbox::calcbboxinst(&mut e.doc, &mut i, &mut ev);
        let b = i.bbox;
        Some(URect {
            x: b.lowerleft.x as f64,
            y: b.lowerleft.y as f64,
            w: b.width as f64,
            h: b.height as f64,
        })
    }

    /// Zoom to the drawing.
    pub fn fit(&mut self) {
        if let Some(r) = self.bbox() {
            let (w, h) = self.canvas;
            self.view.fit(&r, w, h);
            self.generation += 1;
        }
    }

    /// Keep a view per object (as the C program saves `viewscale`/`pcorner` in each
    /// object); a newly shown object is fitted.
    fn sync_view(&mut self, force_fit: bool) {
        let top = self.script.engine.try_borrow().ok().map(|e| e.top);
        if top == self.top && !force_fit {
            return;
        }
        if let Some(old) = self.top {
            self.views.insert(old, self.view);
        }
        self.top = top;
        match top.and_then(|t| self.views.get(&t)).copied() {
            Some(v) if !force_fit => self.view = v,
            _ => self.fit(),
        }
        self.generation += 1;
    }

    /// Set the canvas size (points); keeps the center.
    pub fn set_canvas(&mut self, w: f64, h: f64) {
        if !(w > 0.0 && h > 0.0) || (w, h) == self.canvas {
            return;
        }
        let first = self.canvas == (800.0, 600.0);
        // library pages are laid out to the window (`composelib` uses areawin's size)
        if let Ok(mut e) = self.script.engine.try_borrow_mut() {
            e.window_size = Some((w, h));
        }
        let (ow, oh) = self.canvas;
        let c = self.view.to_user(ow / 2.0, oh / 2.0, oh);
        self.canvas = (w, h);
        self.view.center_on(c.0, c.1, w, h);
        if first {
            self.fit();
        }
        self.generation += 1;
    }

    /// A preview of library object `name` (as listed in library `lib`) fitted into a
    /// `w` x `h` pixel image, drawn like the canvas draws an object. `None` if there is
    /// no such object.
    /// A thumbnail of page `page` (0-based) in a `w` x `h` image, as the page directory
    /// shows it (`composepagelib`); `None` for an unused page slot.
    pub fn preview_page(&mut self, page: usize, w: u32, h: u32) -> Option<Image> {
        let Script { interp, engine, .. } = &mut self.script;
        let mut e = engine.try_borrow_mut().ok()?;
        e.doc.pages.get(page)?.pageinst.as_ref()?;
        let mut ev = InterpEval(interp);
        rxc_text::bbox::calcbbox_page(&mut e.doc, page, &mut ev);
        let opts = rxc_render::RenderOptions {
            size: Some((w.max(1), h.max(1))),
            ..rxc_render::RenderOptions::default()
        };
        Some(rxc_render::render_page_rgba(
            &mut e.doc, &mut ev, page, &opts,
        ))
    }

    pub fn preview_object(&mut self, lib: usize, name: &str, w: u32, h: u32) -> Option<Image> {
        let Script { interp, engine, .. } = &mut self.script;
        let mut e = engine.try_borrow_mut().ok()?;
        let obj = e
            .doc
            .libs
            .get(lib)?
            .objects
            .iter()
            .copied()
            .find(|o| e.doc.obj(*o).is_some_and(|x| x.name == name))?;
        // the instance placing uses (the library's own, with its rotation and parameter
        // values: analoglib3 stores its devices rotated), so the preview shows what will
        // be placed
        let mut inst = match e.name_to_object(name) {
            Some((o, i)) if o == obj => i,
            _ => rxc_model::Instance {
                style: 0,
                position: rxc_geom::Point::new(0, 0),
                rotation: 0.0,
                scale: 1.0,
                thisobject: obj,
                params: Vec::new(),
                bbox: Default::default(),
                schembbox: None,
            },
        };
        inst.position = rxc_geom::Point::new(0, 0);
        let mut ev = InterpEval(interp);
        rxc_text::bbox::calcbboxinst(&mut e.doc, &mut inst, &mut ev);
        // the box in the drawing (rotation and scale applied), as `composelib` measures
        let pts = rxc_text::bbox::objinstbbox(&inst, 0);
        let mut x = rxc_geom::Extents::empty();
        x.add_all(&pts);
        let (llx, lly, urx, ury) = (
            f32::from(x.llx),
            f32::from(x.lly),
            f32::from(x.urx),
            f32::from(x.ury),
        );
        let bw = (urx - llx).max(1.0);
        let bh = (ury - lly).max(1.0);
        let (fw, fh) = (w.max(1) as f32, h.max(1) as f32);
        // fitted with a margin, never enlarged past 2 pixels per unit
        let scale = (0.85 * (fw / bw).min(fh / bh)).min(2.0);
        let x0 = llx - (fw / scale - bw) / 2.0;
        let y0 = lly - (fh / scale - bh) / 2.0;
        let ctm = view_matrix(scale, x0, y0, fh);
        Some(rxc_render::render_instance_as_placed(
            &mut e.doc, &mut ev, &inst, 2.0, &ctm, w, h,
        ))
    }

    /// Render the current object into a `w` x `h` pixel image (`ppp` pixels per point),
    /// selected and edited elements in the select color.
    pub fn render(&mut self, w: u32, h: u32, ppp: f64) -> Image {
        let mut img = Image::new(w.max(1), h.max(1), [255, 255, 255, 255]);
        self.render_into(img.width, img.height, ppp, &mut img.data);
        img
    }

    /// [`Self::render`] into the `w` x `h` RGBA8 pixels `out`, which are left alone if
    /// there is nothing to show.
    pub fn render_into(&mut self, w: u32, h: u32, ppp: f64, out: &mut [u8]) {
        let Script { interp, engine, .. } = &mut self.script;
        let Ok(mut e) = engine.try_borrow_mut() else {
            return;
        };
        let top = e.top;
        let Some(inst) = e.instance(top) else {
            return;
        };
        let ww = e
            .doc
            .pages
            .get(e.doc.page)
            .map(|p| p.wirewidth)
            .unwrap_or(2.0);
        let obj = e.top_obj();
        let mut idxs: Vec<usize> = if e.hierstack.is_empty() {
            e.sel.clone()
        } else {
            Vec::new()
        };
        idxs.extend(self.preview.editing.iter().copied());
        // highlighted nets of the current object, in the highlight color (`AUXCOLOR`)
        let mut hl: Vec<usize> = Vec::new();
        for h in &e.highlights {
            if Some(h.object) == obj && h.path.is_empty() {
                hl.extend(h.parts.iter().copied());
            }
        }
        let mut saved = Vec::new();
        if let Some(o) = obj.and_then(|o| e.doc.obj_mut(o)) {
            for (i, c) in hl
                .into_iter()
                .map(|i| (i, AUXCOLOR))
                .chain(idxs.into_iter().map(|i| (i, SELECTCOLOR)))
            {
                if let Some(p) = o.parts.get_mut(i) {
                    if !saved.iter().any(|(k, _)| *k == i) {
                        saved.push((i, p.color));
                    }
                    p.color = c;
                }
            }
        }
        let v = self.view;
        let m = view_matrix((v.scale * ppp) as f32, v.x0 as f32, v.y0 as f32, h as f32);
        let mut ev = InterpEval(interp);
        let marks = PinMarks {
            ppp: ppp as f32,
            placed: e.settings.pinpointon,
        };
        render_editor_view(&mut e.doc, &mut ev, &inst, ww, &m, w, h, marks, out);
        if let Some(o) = obj.and_then(|o| e.doc.obj_mut(o)) {
            for (i, c) in saved {
                if let Some(p) = o.parts.get_mut(i) {
                    p.color = c;
                }
            }
        }
    }

    // ------------------------------------------------------------------ info

    /// Info bar texts: grid/snap, coordinates, mode, and what is being edited.
    pub fn info(&mut self) -> Info {
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return Info::default();
        };
        let objname = e
            .top_obj()
            .and_then(|o| e.doc.obj(o))
            .map(|o| o.name.clone());
        let pg = e.doc.pages.get(e.doc.page);
        let (grid, snap) = pg
            .map(|p| (p.gridspace, p.snapspace))
            .unwrap_or((32.0, 16.0));
        let name = match e.top {
            InstRef::Page(p) => e
                .doc
                .pages
                .get(p)
                .and_then(|pg| pg.pageinst.as_ref())
                .and_then(|i| e.doc.obj(i.thisobject))
                .map(|o| format!("Page {}: {}", p + 1, o.name))
                .unwrap_or_default(),
            InstRef::LibPage(l) => format!("Library {}", l + 1),
            _ => "Object".to_string(),
        };
        let name = match (&e.top, objname) {
            (InstRef::Elem { .. } | InstRef::Lib { .. }, Some(n)) => format!("Editing: {n}"),
            _ => name,
        };
        // centimetres and decimal inches as the page asks; else fractions of an inch
        let spacing = |v: f32| match pg {
            Some(p) if matches!(p.coordstyle, CM | DEC_INCH) => rxc_script::measure(v, p),
            _ => inches((v * pg.map_or(1.0, |p| p.outscale)) as f64),
        };
        Info {
            grid: format!(
                "Grid {} : Snap {}{}{}",
                spacing(grid),
                spacing(snap),
                if e.settings.gridon { "" } else { " (grid off)" },
                if e.settings.snapto { "" } else { " (snap off)" }
            ),
            coords: self
                .pointer
                .map(|(x, y)| format!("{}, {}", x.round(), y.round()))
                .unwrap_or_default(),
            mode: rxc_engine::EVENT_MODES
                .get(self.mode)
                .copied()
                .unwrap_or("normal")
                .to_string(),
            editing: name,
            selected: e.sel.len(),
        }
    }
}

/// What to do after the unsaved-changes prompt says Save or Discard.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    Quit,
    /// Run this Tcl (loading over the current page).
    Run(String),
}

impl Core {
    /// `quitcheck`: quit, or ask first (Save / Discard / Cancel) when pages or
    /// technologies have unsaved changes.
    pub fn quitcheck(&mut self) {
        let names = self.unsaved();
        if names.is_empty() {
            self.quit = true;
        } else {
            self.open(Dialog::Unsaved(dialogs::UnsavedDlg {
                names,
                pending: Pending::Quit,
                error: String::new(),
            }));
        }
    }

    /// Run `tcl`, which replaces the current page (a file load), asking first when the
    /// page has unsaved changes.
    pub fn run_over_page(&mut self, tcl: &str) -> Result<String, String> {
        let page = self.current_page();
        if self.page_changes(page) == 0 {
            return self.eval(tcl);
        }
        let name = self
            .script
            .engine
            .try_borrow()
            .ok()
            .and_then(|e| {
                e.doc
                    .pages
                    .get(page)
                    .and_then(|p| p.pageinst.as_ref())
                    .map(|i| e.doc.name(i.thisobject).to_string())
            })
            .unwrap_or_default();
        self.open(Dialog::Unsaved(dialogs::UnsavedDlg {
            names: vec![name],
            pending: Pending::Run(tcl.to_string()),
            error: String::new(),
        }));
        Ok(String::new())
    }

    /// Save what has changes before `pending`: each changed page with a file name is
    /// written (`page N save`). Pages without a file name cannot be saved here: the
    /// "save page" dialog opens for the first of them and the pending action is
    /// dropped (as the user has to choose a name first).
    pub fn save_changes(&mut self) -> Result<bool, String> {
        let n = self
            .script
            .engine
            .try_borrow()
            .map(|e| e.doc.pages.len())
            .unwrap_or(0);
        let mut unnamed = None;
        for p in 0..n {
            if self.page_changes(p) == 0 {
                continue;
            }
            let named = self
                .script
                .engine
                .try_borrow()
                .ok()
                .and_then(|e| e.doc.pages.get(p).and_then(|pg| pg.filename.clone()))
                .is_some_and(|f| !f.is_empty());
            if named {
                self.eval(&format!("xcircuit::page {} save", p + 1))?;
            } else if unnamed.is_none() {
                unnamed = Some(p);
            }
        }
        if let Some(p) = unnamed {
            self.eval(&format!("xcircuit::page {}", p + 1))?;
            self.eval("xcircuit::promptsavepage")?;
            return Ok(false);
        }
        Ok(true)
    }

    /// Carry out a pending action after the unsaved-changes prompt.
    pub fn finish_pending(&mut self, p: &Pending) -> Result<String, String> {
        match p {
            Pending::Quit => {
                self.quit = true;
                Ok(String::new())
            }
            Pending::Run(t) => self.eval(t),
        }
    }

    /// Run key-binding function `name` (`Engine::function`) at the pointer, as a key
    /// bound to it would (the catalog functions, "Next Library", ...).
    pub fn function(&mut self, name: &str) -> Result<String, String> {
        let r = {
            let Script { interp, engine, .. } = &mut self.script;
            let Ok(mut e) = engine.try_borrow_mut() else {
                return Err("busy".into());
            };
            let mut ev = InterpEval(interp);
            e.function(name, -1, &mut ev)
        };
        let handled = r.handled;
        self.take_result(r);
        if handled {
            Ok(String::new())
        } else {
            Err(format!("{name}: not available now"))
        }
    }

    /// The library instance under user point (`x`, `y`) on a library page
    /// (`catalog_op`'s test: the instance's center within half its size, at least 100).
    pub fn catalog_hit(&mut self, x: f64, y: f64) -> Option<(usize, String)> {
        let mut e = self.script.engine.try_borrow_mut().ok()?;
        if !matches!(e.top, InstRef::LibPage(_)) {
            return None;
        }
        let o = e.top_obj()?;
        let ob = e.doc.obj(o)?;
        for (k, p) in ob.parts.iter().enumerate() {
            let rxc_model::Kind::Instance(i) = &p.kind else {
                continue;
            };
            let w = i.bbox.width as f64;
            let h = i.bbox.height as f64;
            let cx = i.position.x as f64 + i.bbox.lowerleft.x as f64 + (w / 2.0).floor();
            let cy = i.position.y as f64 + i.bbox.lowerleft.y as f64 + (h / 2.0).floor();
            let rx = if w > 200.0 { (w / 2.0).floor() } else { 100.0 };
            let ry = if h > 200.0 { (h / 2.0).floor() } else { 100.0 };
            if x > cx - rx && x < cx + rx && y < cy + ry && y > cy - ry {
                return Some((k, e.doc.name(i.thisobject).to_string()));
            }
        }
        None
    }

    /// The catalog functions on a library page (`catalog_op` and the `XCF_Library_*`
    /// cases of `functiondispatch`), at user point (`x`, `y`).
    // Ported from xcircuit src/libraries.c (catalog_op) and src/events.c (functiondispatch)
    pub fn catalog_op(&mut self, function: &str, x: f64, y: f64) {
        let lib = match self.script.engine.try_borrow().map(|e| e.top) {
            Ok(InstRef::LibPage(l)) => l,
            _ => {
                self.status = format!("{function}: only on a library page");
                return;
            }
        };
        let _ = lib;
        let hit = self.catalog_hit(x, y);
        match function {
            "Library Pop" | "Library Copy" => {
                let Some((_, name)) = hit.clone() else {
                    return;
                };
                // the pointer stays where it is on the screen while the view changes
                let (_, h) = self.canvas;
                let cp = self.view.to_canvas(x, y, h);
                if let Err(e) = self.eval("xcircuit::page [xcircuit::page]") {
                    self.status = e;
                    return;
                }
                self.pointer = Some(self.view.to_user(cp.0, cp.1, h));
                let copy = function == "Library Copy";
                if let Err(e) = self.start_tool(&Tool::Place { name, copy }) {
                    self.status = e;
                }
            }
            "Library Edit" => {
                self.status = "Library Edit (renaming objects on the library page) is not \
                     available in Rxcircuit yet: rename with `object name`"
                    .into();
            }
            other => {
                if let Err(e) = self.function(other) {
                    self.status = e;
                }
            }
        }
    }
}

/// Info bar contents.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub grid: String,
    pub coords: String,
    pub mode: String,
    pub editing: String,
    pub selected: usize,
}

/// A length in user units as inches (192 units per inch at the default scale), as a
/// fraction when it is one (XCircuit's "1/6 in").
pub fn inches(v: f64) -> String {
    let inch = v / 192.0;
    if !inch.is_finite() {
        return "?".into();
    }
    for d in [1u32, 2, 3, 4, 6, 8, 12, 16, 24, 32, 64] {
        let n = inch * d as f64;
        if (n - n.round()).abs() < 1e-6 && n.round() >= 1.0 {
            let n = n.round() as i64;
            return if d == 1 {
                format!("{n} in")
            } else {
                format!("{n}/{d} in")
            };
        }
    }
    format!("{inch:.3} in")
}

/// `exportpdf <"Current page"|"All pages"> <file>`: what File > Export > Export PDF runs.
fn export_pdf_command(engine: Rc<RefCell<Engine>>) -> rxc_tcl::CmdFn {
    Rc::new(move |it: &mut Interp, a: &[String]| {
        let (Some(pages), Some(file)) = (a.get(1), a.get(2)) else {
            return Err(TclError::msg(
                "wrong # args: should be \"exportpdf pages file\"",
            ));
        };
        let mut path = PathBuf::from(file);
        if path.extension().is_none() {
            path.set_extension("pdf");
        }
        let Ok(mut e) = engine.try_borrow_mut() else {
            return Err(TclError::msg("the drawing is busy"));
        };
        let mut ev = InterpEval(it);
        let pages = if pages.starts_with("All") {
            e.page_list()
        } else {
            vec![e.doc.page]
        };
        for &p in &pages {
            rxc_text::bbox::calcbbox_page(&mut e.doc, p, &mut ev);
        }
        let pdf = e
            .atomic("Export PDF", rxc_engine::Undo::Skip, |e| {
                Ok(rxc_render::pdf_export(&mut e.doc, &mut ev, &pages))
            })
            .map_err(TclError::msg)?;
        std::fs::write(&path, pdf)
            .map_err(|err| TclError::msg(format!("cannot write {}: {err}", path.display())))?;
        e.wprintf(format!("PDF written to {}", path.display()));
        Ok(String::new())
    })
}

/// The window commands: Tk procedures of the wrapper that open dialogs or act on the
/// window, and the view commands (`zoom`, `pan`), which in batch mode only refresh.
fn install_window_commands(it: &mut Interp, q: &Queue, engine: Rc<RefCell<Engine>>) {
    let reg = |it: &mut Interp, name: &str, c: UiCmd| {
        let q = q.clone();
        let f: rxc_tcl::CmdFn = Rc::new(move |_i: &mut Interp, _a: &[String]| push(&q, c.clone()));
        it.register(name, f);
    };
    // the window has no one to type on stdin: reading it would freeze the window
    for name in ["gets", "read", "chan"] {
        let Some(real) = it.take_native(name) else {
            continue;
        };
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            if a.iter().skip(1).any(|w| w == "stdin") {
                return Err(TclError::msg("stdin cannot be read in the window"));
            }
            real(it, a)
        });
        it.register(name, f);
    }
    it.register("exportpdf", export_pdf_command(engine));
    it.register(
        "help",
        Rc::new(|_i: &mut Interp, a: &[String]| {
            crate::help_cmd::help(a.get(1..).unwrap_or_default()).map_err(TclError::msg)
        }),
    );
    reg(it, "xcircuit::raiseconsole", UiCmd::Console);
    reg(it, "xcircuit::raiseterminal", UiCmd::Terminal);
    reg(it, "xcircuit::helpwindow", UiCmd::Help);
    reg(it, "xcircuit::saveundolimit", UiCmd::SaveUndoLimit);
    reg(it, "xcircuit::keyhelp", UiCmd::KeyHelp);
    reg(it, "xcircuit::raisemanager", UiCmd::LibraryManager);
    reg(it, "xcircuit::closewindow", UiCmd::QuitCheck);
    reg(it, "xcircuit::quit", UiCmd::QuitCheck);
    reg(it, "quit", UiCmd::QuitCheck);
    // `quitnocheck` does not ask
    reg(it, "quitnocheck", UiCmd::Quit);
    reg(it, "xcircuit::quitnocheck", UiCmd::Quit);
    for name in dialogs::PROMPTS {
        let q = q.clone();
        let n = name.to_string();
        let f: rxc_tcl::CmdFn = Rc::new(move |_i: &mut Interp, a: &[String]| {
            push(
                &q,
                UiCmd::Prompt(n.clone(), a.iter().skip(1).cloned().collect()),
            )
        });
        it.register(&format!("xcircuit::{name}"), f);
    }
    {
        let q = q.clone();
        let f: rxc_tcl::CmdFn =
            Rc::new(
                move |_i: &mut Interp, a: &[String]| match a.get(1).map(String::as_str) {
                    Some("disable") | Some("hide") => push(&q, UiCmd::Toolbar(false)),
                    Some("enable") | Some("show") | None => push(&q, UiCmd::Toolbar(true)),
                    Some(o) => Err(TclError::msg(format!(
                        "bad option \"{o}\": must be enable or disable"
                    ))),
                },
            );
        it.register("xcircuit::toolbar", f);
    }
    {
        const USAGE: &str = "usage: history ?save ?-commands? ?-force? fileName?";
        let q = q.clone();
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            let Some((op, rest)) = a.get(1..).and_then(<[String]>::split_first) else {
                return push(&q, UiCmd::History);
            };
            if op != "save" {
                return Err(TclError::msg(USAGE));
            }
            let (mut commands, mut force, mut file) = (false, false, None);
            for w in rest {
                match w.as_str() {
                    "-commands" => commands = true,
                    "-force" => force = true,
                    _ if file.is_none() && !w.is_empty() && !w.starts_with('-') => file = Some(w),
                    _ => return Err(TclError::msg(USAGE)),
                }
            }
            let Some(file) = file else {
                return Err(TclError::msg(USAGE));
            };
            // (the script may change the folder before the window saves)
            let path = it.call(&["file".into(), "normalize".into(), file.clone()])?;
            push(
                &q,
                UiCmd::SaveHistory {
                    path: path.into(),
                    commands,
                    force,
                },
            )
        });
        it.register("history", f);
    }
    // zoom: keep the batch command for its checks and `zoom factor`
    let _ = it.eval_global("namespace eval ::rxc_ui {}");
    let have_batch = it
        .eval_global("rename ::xcircuit::zoom ::rxc_ui::zoom")
        .is_ok();
    {
        let q = q.clone();
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            let arg = a.get(1).map(String::as_str);
            let cmd = match arg {
                None => Some(UiCmd::Redraw),
                Some("in") => Some(UiCmd::ZoomIn),
                Some("out") => Some(UiCmd::ZoomOut),
                Some("view") => Some(UiCmd::Fit),
                Some(v) => match v.trim().parse::<f64>() {
                    Ok(f) if f.is_finite() && f > 0.0 => Some(UiCmd::Zoom(f)),
                    Ok(_) => return Err(TclError::msg("Negative/Zero zoom factors not allowed.")),
                    Err(_) => None,
                },
            };
            match cmd {
                Some(c) => push(&q, c),
                None if have_batch => {
                    let mut w = vec!["::rxc_ui::zoom".to_string()];
                    w.extend(a.iter().skip(1).cloned());
                    it.call(&w)
                }
                None => Err(TclError::msg("bad option: must be in, out, view or factor")),
            }
        });
        it.register("xcircuit::zoom", f.clone());
        it.register("zoom", f);
    }
    {
        let q = q.clone();
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            let amount = a
                .get(2)
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(0.5);
            let c = match a.get(1).map(String::as_str) {
                Some("left") => UiCmd::PanFraction(-amount, 0.0),
                Some("right") => UiCmd::PanFraction(amount, 0.0),
                Some("up") => UiCmd::PanFraction(0.0, amount),
                Some("down") => UiCmd::PanFraction(0.0, -amount),
                Some("here") | Some("center") | Some("follow") => {
                    let p = it.call(&["xcircuit::here".to_string()])?;
                    let v: Vec<f64> = p
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    match v.as_slice() {
                        [x, y] => UiCmd::CenterOn(*x, *y),
                        _ => UiCmd::Redraw,
                    }
                }
                Some(pos) => {
                    let s = pos.replace(['{', '}'], " ");
                    let v: Vec<f64> = s
                        .split_whitespace()
                        .filter_map(|s| s.parse().ok())
                        .collect();
                    match v.as_slice() {
                        [x, y] if x.is_finite() && y.is_finite() => UiCmd::CenterOn(*x, *y),
                        _ => {
                            return Err(TclError::msg(format!(
                                "bad option \"{pos}\": must be here, left, right, up, down, center, follow or a position"
                            )))
                        }
                    }
                }
                None => {
                    return Err(TclError::msg(
                        "wrong # args: should be \"pan option ?arg ...?\"",
                    ))
                }
            };
            push(&q, c)
        });
        it.register("xcircuit::pan", f.clone());
        it.register("pan", f);
    }
    // `label insert special` without a character code opens the chooser (`dospecial`)
    if it
        .eval_global("rename ::xcircuit::label ::rxc_ui::label")
        .is_ok()
    {
        let q = q.clone();
        let f: rxc_tcl::CmdFn = Rc::new(move |it: &mut Interp, a: &[String]| {
            let words: Vec<&str> = a.iter().skip(1).map(String::as_str).collect();
            if words.len() == 2
                && words.first().is_some_and(|w| *w == "insert")
                && words.get(1).is_some_and(|w| *w == "special")
            {
                // the engine enters the font-catalog mode (`dospecial`); the window
                // shows the chooser
                it.call(&[
                    "::rxc_ui::label".to_string(),
                    "insert".to_string(),
                    "special".to_string(),
                ])?;
                return push(&q, UiCmd::Special);
            }
            let mut w = vec!["::rxc_ui::label".to_string()];
            w.extend(a.iter().skip(1).cloned());
            it.call(&w)
        });
        it.register("xcircuit::label", f.clone());
        it.register("label", f);
    }
    // text import (text.tcl's xcircuit::importtext, without Tk)
    let _ = it.eval_global(
        "proc xcircuit::importtext {filename} {\n\
           set ffile [open $filename]\n\
           set tlist {}\n\
           if {[gets $ffile line] >= 0} {\n\
             set line [string map {\\t \"        \"} $line]\n\
             lappend tlist [list Text $line]\n\
             while {[gets $ffile line] >= 0} {\n\
               set line [string map {\\t \"        \"} $line]\n\
               lappend tlist Return\n\
               lappend tlist [list Text $line]\n\
             }\n\
           }\n\
           close $ffile\n\
           label make normal $tlist \"0 0\"\n\
         }\n\
         if {![info exists ::XCOps(forcenets)]} {set ::XCOps(forcenets) 0}\n\
         if {![info exists ::XCOps(spiceend)]} {set ::XCOps(spiceend) true}\n\
         if {![info exists ::XCOps(technology)]} {set ::XCOps(technology) (user)}\n\
         if {![info exists ::XCOps(library)]} {set ::XCOps(library) User}",
    );
}
