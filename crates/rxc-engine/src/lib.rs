// SPDX-License-Identifier: MIT
//! rxc-engine (L4): the editing engine.
//!
//! [`Engine`] owns the document ([`Doc`]), the library search path ([`Env`]), the
//! current page and edit hierarchy (push stack), the selection, the undo/redo history and
//! the window settings the C program keeps in `areawin`. Every user action is a command
//! of the [`registry`]; the Tcl `xcircuit::` commands (rxc-script), the CLI and MCP call
//! the same engine operations. A command runs atomically: [`Engine::atomic`] restores the
//! state if it fails and records one undo step if it succeeds.
//!
//! Element handles: the C program identifies elements by their address. The engine gives
//! every element a stable [`Handle`] (kept in a table parallel to each object's parts),
//! printed by rxc-script as `H%08X` like the C handles.

pub mod edit;
pub mod graphic;
pub mod highlight;
pub mod import;
pub mod keys;
pub mod library;
pub mod netlist;
pub mod numbers;
pub mod pages;
pub mod params;
pub mod registry;
pub mod text;
pub mod tools;

pub use highlight::Highlight;
pub use rxc_format::Env;
pub use rxc_model::{self as model, Doc, Element, Kind, ObjId, Point};

use rxc_model::params::ExprEval;
use rxc_model::*;
use std::collections::HashMap;

/// A stable element identity (the C element pointer).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle(pub u64);

/// First handle value: handles print as at least 8 hex digits, like C pointers.
const HANDLE_BASE: u64 = 0x1000_0000;

/// An object instance the editor can make current (`areawin->topinstance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstRef {
    /// The instance of page `n`.
    Page(usize),
    /// An instance element of `parent`.
    Elem { parent: ObjId, handle: Handle },
    /// A library page instance (`instlist` entry `idx` of library `lib`).
    Lib { lib: usize, idx: usize },
    /// The page of library `lib` (`xobjs.libtop[LIBRARY + lib]`), whose parts are the
    /// library's instances and their names ([`Engine::compose_library`]).
    LibPage(usize),
}

/// Event modes (`eventmode`), in the order `xcircuit::eventmode` names them.
pub const EVENT_MODES: [&str; 24] = [
    "normal", "undo", "move", "copy", "pan", "selarea", "rescale", "catalog", "cattext", "fontcat",
    "efontcat", "text", "wire", "box", "arc", "spline", "etext", "epoly", "earc", "espline",
    "epath", "einst", "assoc", "catmove",
];
pub const NORMAL_MODE: usize = 0;
pub const MOVE_MODE: usize = 2;
pub const COPY_MODE: usize = 3;
pub const CATALOG_MODE: usize = 7;
pub const TEXT_MODE: usize = 11;
pub const ETEXT_MODE: usize = 16;

/// Box edit styles (`areawin->boxedit`).
pub const MANHATTAN: i32 = 1;
pub const RHOMBOIDX: i32 = 2;
pub const RHOMBOIDY: i32 = 3;
pub const RHOMBOIDA: i32 = 4;
/// Path edit style (`areawin->pathedit`).
pub const TANGENTS: i32 = 1;

/// `flags` bits of the C program.
pub const LIBOVERRIDE: u32 = 0x01;
pub const LIBLOADED: u32 = 0x02;
pub const COLOROVERRIDE: u32 = 0x04;
pub const FONTOVERRIDE: u32 = 0x08;
pub const KEYOVERRIDE: u32 = 0x10;

/// All element types (`ALL_TYPES`).
pub const ALL_TYPES: u16 = OBJINST | LABEL | POLYGON | ARC | SPLINE | PATH | GRAPHIC;

/// The window settings of the C program (`XCWindowData`), batch-mode defaults.
#[derive(Clone, Debug)]
pub struct Settings {
    pub psfont: usize,
    pub anchor: u16,
    pub textscale: f32,
    pub linewidth: f32,
    pub zoomfactor: f32,
    pub style: u16,
    pub color: i32,
    pub invert: bool,
    pub axeson: bool,
    pub snapto: bool,
    pub gridon: bool,
    /// Draw the grid as dots at the grid points instead of lines (window display only;
    /// Rxcircuit option, not saved in files).
    pub grid_dots: bool,
    pub center: bool,
    pub bboxon: bool,
    pub filter: u16,
    pub editinplace: bool,
    pub manhatn: bool,
    pub boxedit: i32,
    pub pathedit: i32,
    pub pinpointon: bool,
    pub showclipmasks: bool,
    pub pinattach: bool,
    pub buschar: u8,
}

impl Default for Settings {
    // Ported from xcircuit src/xcircuit.c (create_new_window)
    fn default() -> Self {
        Settings {
            psfont: 0,
            anchor: FLIPINV,
            textscale: 1.0,
            linewidth: 1.0,
            zoomfactor: 1.5,
            style: UNCLOSED,
            color: DEFAULTCOLOR,
            invert: false,
            axeson: true,
            snapto: true,
            gridon: true,
            grid_dots: false,
            center: true,
            bboxon: false,
            filter: ALL_TYPES,
            editinplace: true,
            manhatn: false,
            boxedit: MANHATTAN,
            pathedit: TANGENTS,
            pinpointon: false,
            showclipmasks: true,
            pinattach: false,
            buschar: b'(',
        }
    }
}

/// Program-wide settings (`xobjs`).
#[derive(Clone, Debug)]
pub struct Globals {
    pub suspend: i32,
    pub hold: bool,
    pub retain_backup: bool,
    pub showtech: bool,
    pub filesearchpath: Option<String>,
    pub libsearchpath: Option<String>,
}

impl Default for Globals {
    fn default() -> Self {
        Globals {
            suspend: -1,
            hold: true,
            retain_backup: false,
            showtech: false,
            filesearchpath: None,
            libsearchpath: None,
        }
    }
}

/// A message the C program would print. The Tcl layer needs the kind: the C status
/// printing goes through Tcl and leaves "1" (window messages) or "" (console output) as
/// the interpreter result.
#[derive(Clone, Debug, PartialEq)]
pub enum Print {
    /// `Wprintf`: status line, copied to stdout/stderr.
    Status(String),
    /// `W1printf`/`W2printf`/`W3printf`: coordinate, page-name or status window only.
    Window(String),
    /// `Fprintf(stdout|stderr)`.
    Console(String),
}

/// Undo steps kept when nothing else is set (`undo limit`).
pub const UNDO_DEFAULT: usize = 10;
/// The most undo steps that can be set.
pub const UNDO_MAX: usize = 30;

/// `undo series` operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Series {
    Start,
    End,
    Cancel,
}

/// The state before a command, from [`Engine::begin_command`].
pub struct UndoPoint {
    snap: Snapshot,
    steps: u64,
}

/// Whether a command is recorded for undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undo {
    Record,
    /// Run atomically but do not record (commands that do not change the document).
    Skip,
}

/// Each object's element handles, parallel to its parts.
type Ids = Shared<HashMap<ObjId, Shared<Vec<u64>>>>;

#[derive(Clone)]
struct Snapshot {
    doc: Doc,
    ids: Ids,
    sel: Vec<usize>,
    top: InstRef,
    stack: Vec<InstRef>,
    hierstack: Vec<InstRef>,
    label: String,
}

/// The editing engine.
pub struct Engine {
    pub doc: Doc,
    pub env: Env,
    /// Selected elements: indices into the current object's parts (`selectlist`).
    pub sel: Vec<usize>,
    /// The current instance (`areawin->topinstance`).
    pub top: InstRef,
    /// The push stack (`areawin->stack`); the last entry is the most recent.
    pub stack: Vec<InstRef>,
    pub settings: Settings,
    pub globals: Globals,
    pub eventmode: usize,
    /// `areawin->save`: reference point for relative moves.
    pub save: Point,
    /// Pointer position in user coordinates (`UGetCursorPos`). In batch mode the C
    /// program has no window; this is the position it reports for the fixture view.
    pub cursor: Point,
    pub keys: keys::KeyBindings,
    pub flags: u32,
    /// `areawin->textpos`: the text cursor in the label being edited.
    pub textpos: usize,
    /// `areawin->textend`: start of a text selection to delete (0 = none).
    pub textend: usize,
    /// Open `undo series start` levels: recorded steps made while a series is open merge
    /// into one undo step.
    pub undo_collect: u8,
    /// Whether the open series already has its undo step.
    series_pushed: bool,
    /// Number of steps recorded so far (also counts steps merged into a series).
    steps: u64,
    /// Messages printed by the last commands (drained by the caller).
    pub prints: Vec<Print>,
    /// Internal tag calls (`XcInternalTagCall`) made by the last commands.
    pub tag_calls: Vec<Vec<String>>,
    ids: Ids,
    /// Handles of page and library instances (not elements of any object).
    inst_ids: HashMap<InstRef, u64>,
    /// `areawin->hierstack`: the instances leading from the current object to the object
    /// whose elements are selected (hierarchical handles `H…/H…`), outermost first.
    /// Empty: the selection is in the current object.
    pub hierstack: Vec<InstRef>,
    /// The drawing window's size in canvas units (`areawin->width`, `height`); `None` in
    /// batch mode, where the C program has no window. Library pages are laid out to it.
    pub window_size: Option<(f64, f64)>,
    /// The netlister state kept between netlist commands, and the document it was
    /// computed for (any change of the document invalidates it).
    netlister: Option<(rxc_netlist::Netlister, Doc)>,
    next_id: u64,
    /// Undo steps kept, 1 to [`UNDO_MAX`].
    undo_limit: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    in_atomic: bool,
    /// Interactive tool state (`tools`): the operation in progress between events.
    pub tool: tools::ToolState,
    /// The highlighted net of the current object, to draw in the highlight color
    /// (`highlightnetlist`); see [`highlight`].
    pub highlights: Vec<Highlight>,
    hl: Option<highlight::HighlightState>,
    /// UI requests made by functions run outside [`Engine::tool_event`] (for example
    /// by `xcircuit::action`); a UI drains them after running a script command.
    pub ui_requests: Vec<tools::UiRequest>,
}

/// Engine errors are the messages the C commands report.
pub type EResult<T> = Result<T, String>;

impl Engine {
    /// A new engine after XCircuit's startup (fonts, default libraries, colors).
    pub fn new(env: Env) -> Engine {
        let mut doc = Doc::new();
        rxc_format::fonts::startup(&mut doc, &env);
        Engine::with_doc(doc, env)
    }

    /// An engine on an existing document.
    pub fn with_doc(doc: Doc, env: Env) -> Engine {
        let mut settings = Settings::default();
        settings.psfont = doc.font_index("Helvetica").unwrap_or(0);
        let page = doc.page;
        let mut e = Engine {
            doc,
            env,
            sel: Vec::new(),
            top: InstRef::Page(page),
            stack: Vec::new(),
            settings,
            globals: Globals::default(),
            eventmode: NORMAL_MODE,
            save: Point::new(0, 0),
            cursor: Point::new(-252, 253),
            keys: keys::KeyBindings::default(),
            flags: 0,
            textpos: 0,
            textend: 0,
            undo_collect: 0,
            series_pushed: false,
            steps: 0,
            prints: Vec::new(),
            tag_calls: Vec::new(),
            ids: Ids::default(),
            inst_ids: HashMap::new(),
            hierstack: Vec::new(),
            window_size: None,
            netlister: None,
            next_id: HANDLE_BASE,
            undo_limit: UNDO_DEFAULT,
            undo: Vec::new(),
            redo: Vec::new(),
            in_atomic: false,
            tool: tools::ToolState::default(),
            highlights: Vec::new(),
            hl: None,
            ui_requests: Vec::new(),
        };
        e.settings.buschar = e.doc.buschar;
        e
    }

    // ----------------------------------------------------------------- messages

    /// `Wprintf`
    pub fn wprintf(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.doc.log.push(s.clone());
        self.prints.push(Print::Status(s));
    }

    /// `W1printf`/`W2printf`/`W3printf`
    pub fn wnprintf(&mut self, s: impl Into<String>) {
        self.prints.push(Print::Window(s.into()));
    }

    /// `Fprintf(stdout|stderr)`
    pub fn fprintf(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.doc.log.push(s.clone());
        self.prints.push(Print::Console(s));
    }

    /// `XcInternalTagCall`
    pub fn tag_call(&mut self, words: &[&str]) {
        self.tag_calls
            .push(words.iter().map(|s| s.to_string()).collect());
    }

    // ----------------------------------------------------------------- atomic / undo

    fn snapshot(&mut self, label: &str) -> Snapshot {
        Snapshot {
            doc: self.doc.state(),
            ids: self.ids.clone(),
            sel: self.sel.clone(),
            top: self.top,
            stack: self.stack.clone(),
            hierstack: self.hierstack.clone(),
            label: label.to_string(),
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.doc = s.doc;
        self.ids = s.ids;
        self.sel = s.sel;
        self.top = s.top;
        self.stack = s.stack;
        self.hierstack = s.hierstack;
    }

    /// Run `f` as one atomic command: on error the state is restored; on success with
    /// `Undo::Record`, one undo step is recorded (if the document changed). Nested calls
    /// join the outer command.
    pub fn atomic<T>(
        &mut self,
        label: &str,
        undo: Undo,
        f: impl FnOnce(&mut Engine) -> EResult<T>,
    ) -> EResult<T> {
        if self.in_atomic {
            return f(self);
        }
        let snap = self.snapshot(label);
        self.in_atomic = true;
        let r = f(self);
        self.in_atomic = false;
        self.doc.reuse(&snap.doc);
        self.sync_highlights();
        match r {
            Ok(v) => {
                if undo == Undo::Record && !docs_equal(&snap.doc, &self.doc) {
                    self.push_undo(snap);
                }
                Ok(v)
            }
            Err(e) => {
                let prints = std::mem::take(&mut self.prints);
                let log = std::mem::take(&mut self.doc.log);
                self.restore(snap);
                self.prints = prints;
                self.doc.log = log;
                Err(e)
            }
        }
    }

    /// Record `snap` (the state before a change) as an undo step, or merge it into the step
    /// of the open undo series.
    fn push_undo(&mut self, snap: Snapshot) {
        self.steps += 1;
        self.redo.clear();
        if self.undo_collect > 0 && self.series_pushed {
            return;
        }
        self.undo.push(snap);
        self.trim_history();
        if self.undo_collect > 0 {
            self.series_pushed = true;
        }
    }

    /// Drop the steps furthest from now that are over the limit.
    fn trim_history(&mut self) {
        let over = self.undo.len().saturating_sub(self.undo_limit);
        self.undo.drain(..over);
        let room = self.undo_limit - self.undo.len();
        let over = self.redo.len().saturating_sub(room);
        self.redo.drain(..over);
    }

    /// How many undo steps are kept.
    pub fn undo_limit(&self) -> usize {
        self.undo_limit
    }

    /// `undo limit <n>`: keep `n` undo steps; older ones over that are freed now.
    pub fn set_undo_limit(&mut self, n: usize) -> EResult<()> {
        if !(1..=UNDO_MAX).contains(&n) {
            return Err(format!("undo limit: must be a number from 1 to {UNDO_MAX}"));
        }
        self.undo_limit = n;
        self.trim_history();
        Ok(())
    }

    /// Changes recorded so far. Unlike [`Engine::history_len`] it still grows when the
    /// history is full.
    pub fn changes_recorded(&self) -> u64 {
        self.steps
    }

    /// `undo series start|end|cancel`: group the following changes into one undo step.
    pub fn undo_series(&mut self, op: Series) {
        match op {
            Series::Start => self.undo_collect = self.undo_collect.saturating_add(1),
            Series::End => self.undo_collect = self.undo_collect.saturating_sub(1),
            Series::Cancel => self.undo_collect = 0,
        }
        if self.undo_collect == 0 {
            self.series_pushed = false;
        }
    }

    /// Start a command whose changes are recorded as one undo step by [`Engine::end_command`]
    /// (for callers such as the Tcl commands, which change the document directly). A page
    /// change alone is not recorded, as in XCircuit.
    pub fn begin_command(&mut self, label: &str) -> UndoPoint {
        UndoPoint {
            snap: self.snapshot(label),
            steps: self.steps,
        }
    }

    /// Finish a command started with [`Engine::begin_command`]: record one undo step if the
    /// document's content changed and the command did not record its own steps.
    pub fn end_command(&mut self, p: UndoPoint) {
        self.doc.reuse(&p.snap.doc);
        if self.steps == p.steps && content_changed(&p.snap.doc, &self.doc) {
            self.push_undo(p.snap);
        }
        self.sync_highlights();
    }

    /// Undo the last recorded command (`undo_action`). Returns false if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        let label = s.label.clone();
        let cur = self.snapshot(&label);
        let log = std::mem::take(&mut self.doc.log);
        self.restore(s);
        self.doc.log = log;
        self.redo.push(cur);
        self.fix_selection();
        self.sync_highlights();
        true
    }

    /// Redo the last undone command (`redo_action`).
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        let label = s.label.clone();
        let cur = self.snapshot(&label);
        let log = std::mem::take(&mut self.doc.log);
        self.restore(s);
        self.doc.log = log;
        self.undo.push(cur);
        self.fix_selection();
        self.sync_highlights();
        true
    }

    /// Number of undo and redo steps available.
    pub fn history_len(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    fn fix_selection(&mut self) {
        let n = self.top_parts_len();
        self.sel.retain(|&i| i < n);
    }

    // ----------------------------------------------------------------- handles

    /// Keep the handle table of `obj` parallel to its parts. Parts added or removed
    /// behind the engine's back (the netlister's temporary pin labels, which go at the
    /// end) keep the handles of the parts before them.
    fn ensure_ids(&mut self, obj: ObjId) {
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        // (looking first: writing would copy a table the undo history uses)
        if self.ids.get(&obj).is_some_and(|v| v.len() == n) {
            return;
        }
        let start = self.next_id;
        let v = self.ids.entry(obj).or_default();
        if v.len() > n {
            v.truncate(n);
        } else if v.len() < n {
            let add = (n - v.len()) as u64;
            v.extend(start..start + add);
            self.next_id += add;
        }
    }

    /// The handle of part `idx` of `obj`.
    pub fn handle_of(&mut self, obj: ObjId, idx: usize) -> Option<Handle> {
        self.ensure_ids(obj);
        self.ids
            .get(&obj)
            .and_then(|v| v.get(idx))
            .map(|&h| Handle(h))
    }

    /// The handles of all parts of `obj`.
    pub fn handles(&mut self, obj: ObjId) -> Vec<Handle> {
        self.ensure_ids(obj);
        self.ids
            .get(&obj)
            .map(|v| v.iter().map(|&h| Handle(h)).collect())
            .unwrap_or_default()
    }

    /// Index of the element with handle `h` in `obj`.
    pub fn index_of(&mut self, obj: ObjId, h: Handle) -> Option<usize> {
        self.ensure_ids(obj);
        self.ids
            .get(&obj)
            .and_then(|v| v.iter().position(|&x| x == h.0))
    }

    /// `CheckHandle(h, NULL)`: is `h` an element of any page or library object?
    pub fn find_handle(&mut self, h: Handle) -> Option<(ObjId, usize)> {
        let mut objs: Vec<ObjId> = self.doc.pages.iter().filter_map(|p| p.object()).collect();
        for l in &self.doc.libs {
            objs.extend(l.objects.iter().copied());
            objs.extend(l.page);
        }
        for o in objs {
            if let Some(i) = self.index_of(o, h) {
                return Some((o, i));
            }
        }
        None
    }

    /// The handle of an instance: the element handle of an instance element, or the handle
    /// given to a page instance or a library instance (`Tcl_NewHandleObj(pageinst)`).
    pub fn inst_handle(&mut self, r: InstRef) -> Handle {
        if let InstRef::Elem { handle, .. } = r {
            return handle;
        }
        if let Some(&h) = self.inst_ids.get(&r) {
            return Handle(h);
        }
        let h = self.next_id;
        self.next_id += 1;
        self.inst_ids.insert(r, h);
        Handle(h)
    }

    /// The instance handle `h` refers to: an instance element of a page or library
    /// object, a page instance or a library instance. None if `h` is not an instance.
    pub fn find_inst_handle(&mut self, h: Handle) -> Option<InstRef> {
        if let Some((o, i)) = self.find_handle(h) {
            let is_inst = self
                .doc
                .obj(o)
                .and_then(|x| x.parts.get(i))
                .is_some_and(|e| e.as_instance().is_some());
            return is_inst.then_some(InstRef::Elem {
                parent: o,
                handle: h,
            });
        }
        let r = self
            .inst_ids
            .iter()
            .find(|(_, &v)| v == h.0)
            .map(|(k, _)| *k)?;
        self.instance(r).map(|_| r)
    }

    /// A copy of the instance `r` refers to.
    pub fn instance(&mut self, r: InstRef) -> Option<Instance> {
        match r {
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
                .map(|(i, _)| i.clone()),
            InstRef::LibPage(lib) => {
                let o = self.doc.libs.get(lib).and_then(|l| l.page)?;
                Some(library::page_instance(o))
            }
        }
    }

    /// Append an element to `obj`; returns its handle and index.
    pub fn push_part(&mut self, obj: ObjId, e: impl Into<Shared<Element>>) -> (Handle, usize) {
        self.ensure_ids(obj);
        let id = self.next_id;
        self.next_id += 1;
        let mut idx = 0;
        if let Some(o) = self.doc.obj_mut(obj) {
            o.parts.push(e.into());
            idx = o.parts.len() - 1;
        }
        if let Some(v) = self.ids.get_mut(&obj) {
            v.push(id);
        }
        (Handle(id), idx)
    }

    /// Remove parts (by index) from `obj`; returns them in the order given.
    pub fn remove_parts(&mut self, obj: ObjId, idxs: &[usize]) -> Vec<(Handle, Shared<Element>)> {
        self.ensure_ids(obj);
        let mut sorted: Vec<usize> = idxs.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let mut removed: Vec<(usize, Handle, Shared<Element>)> = Vec::new();
        for &i in sorted.iter().rev() {
            let e = match self.doc.obj_mut(obj) {
                Some(o) if i < o.parts.len() => o.parts.remove(i),
                _ => continue,
            };
            let h = match self.ids.get_mut(&obj) {
                Some(v) if i < v.len() => v.remove(i),
                _ => 0,
            };
            removed.push((i, Handle(h), e));
        }
        let mut out = Vec::new();
        for &i in idxs {
            if let Some(p) = removed.iter().position(|r| r.0 == i) {
                let r = removed.swap_remove(p);
                out.push((r.1, r.2));
            }
        }
        out
    }

    /// Reorder the parts of `obj`: `order[k]` is the old index of the new part `k`.
    pub fn reorder_parts(&mut self, obj: ObjId, order: &[usize]) {
        self.ensure_ids(obj);
        let Some(o) = self.doc.obj_mut(obj) else {
            return;
        };
        if order.len() != o.parts.len() {
            return;
        }
        let old = o.parts.clone();
        let mut new = Vec::with_capacity(old.len());
        for &k in order {
            if let Some(e) = old.get(k) {
                new.push(e.clone());
            }
        }
        if new.len() == old.len() {
            o.parts = new;
            if let Some(v) = self.ids.get_mut(&obj) {
                let oldv = v.clone();
                **v = order.iter().filter_map(|&k| oldv.get(k).copied()).collect();
            }
        }
    }

    // ----------------------------------------------------------------- current object

    /// The object of an instance reference.
    pub fn inst_obj(&mut self, r: InstRef) -> Option<ObjId> {
        match r {
            InstRef::Page(p) => self.doc.pages.get(p).and_then(|pg| pg.object()),
            InstRef::Elem { parent, handle } => {
                let i = self.index_of(parent, handle)?;
                self.doc
                    .obj(parent)
                    .and_then(|o| o.parts.get(i))
                    .and_then(|e| e.as_instance())
                    .map(|i| i.thisobject)
            }
            InstRef::Lib { lib, idx } => self
                .doc
                .libs
                .get(lib)
                .and_then(|l| l.instlist.get(idx))
                .map(|(i, _)| i.thisobject),
            InstRef::LibPage(lib) => self.doc.libs.get(lib).and_then(|l| l.page),
        }
    }

    /// The object being edited (`topobject`).
    pub fn top_obj(&mut self) -> Option<ObjId> {
        let t = self.top;
        self.inst_obj(t).or_else(|| self.doc.top())
    }

    /// The object whose elements are selected: the object of the innermost hierarchical
    /// selection instance, or the current object (`SELTOGENERICPTR`).
    pub fn sel_obj(&mut self) -> Option<ObjId> {
        if let Some(&r) = self.hierstack.last() {
            if let Some(o) = self.inst_obj(r) {
                return Some(o);
            }
        }
        self.top_obj()
    }

    fn top_parts_len(&mut self) -> usize {
        self.sel_obj()
            .and_then(|o| self.doc.obj(o))
            .map(|o| o.parts.len())
            .unwrap_or(0)
    }

    /// A part of the object whose elements are selected ([`Engine::sel_obj`]).
    pub fn top_part(&mut self, idx: usize) -> Option<&Element> {
        let o = self.sel_obj()?;
        self.doc.obj(o)?.parts.get(idx).map(|e| &**e)
    }

    /// A mutable part of the object whose elements are selected.
    pub fn top_part_mut(&mut self, idx: usize) -> Option<&mut Element> {
        let o = self.sel_obj()?;
        self.doc.obj_mut(o)?.parts.get_mut(idx).map(|e| &mut **e)
    }

    /// The element type code of selection entry `k` (`SELECTTYPE`).
    pub fn sel_type(&mut self, k: usize) -> u16 {
        let Some(&i) = self.sel.get(k) else { return 0 };
        self.top_part(i).map(|e| e.type_code()).unwrap_or(0)
    }

    /// Handles of the selected elements.
    pub fn selected_handles(&mut self) -> Vec<Handle> {
        let Some(o) = self.sel_obj() else {
            return Vec::new();
        };
        let sel = self.sel.clone();
        sel.iter().filter_map(|&i| self.handle_of(o, i)).collect()
    }

    /// `GetPartNumber`: index of `h` in the current object if its type is in `mask`;
    /// Err(true) = not found, Err(false) = wrong type.
    pub fn part_number(&mut self, h: Handle, mask: u16) -> Result<usize, bool> {
        let Some(o) = self.sel_obj() else {
            return Err(true);
        };
        match self.index_of(o, h) {
            None => Err(true),
            Some(i) => {
                let t = self
                    .doc
                    .obj(o)
                    .and_then(|ob| ob.parts.get(i))
                    .map(|e| e.type_code())
                    .unwrap_or(0);
                if t & mask != 0 {
                    Ok(i)
                } else {
                    Err(false)
                }
            }
        }
    }

    /// `unselect_all`
    pub fn unselect_all(&mut self) {
        self.sel.clear();
        self.hierstack.clear();
        self.tool.selcycles.clear();
    }

    /// Replace the selection (indices into the current object).
    pub fn set_selection(&mut self, idxs: Vec<usize>) {
        let n = self.top_parts_len();
        self.sel = idxs.into_iter().filter(|&i| i < n).collect();
    }

    /// `select_element(mask)` at the cursor: select the topmost element whose bounding box
    /// contains the cursor point. Returns the number of elements added.
    pub fn select_at_cursor(&mut self, mask: u16, ev: &mut dyn ExprEval) -> usize {
        let Some(o) = self.top_obj() else { return 0 };
        let p = self.cursor;
        let n = self.doc.obj(o).map(|ob| ob.parts.len()).unwrap_or(0);
        for i in (0..n).rev() {
            if self.sel.contains(&i) {
                continue;
            }
            let Some(e) = self.doc.obj(o).and_then(|ob| ob.parts.get(i)).cloned() else {
                continue;
            };
            if e.type_code() & mask == 0 || e.flags & SELECT_HIDE != 0 {
                continue;
            }
            let params = self
                .doc
                .obj(o)
                .map(|ob| ob.params.clone())
                .unwrap_or_default();
            let ctx = rxc_model::params::ParamCtx {
                objparams: &params,
                inst: None,
            };
            let mut ext = rxc_geom::Extents::empty();
            rxc_text::bbox::calcbboxsingle(&self.doc, &e, &ctx, &mut ext, ev);
            if !ext.is_empty()
                && p.x >= ext.llx
                && p.x <= ext.urx
                && p.y >= ext.lly
                && p.y <= ext.ury
            {
                self.sel.push(i);
                return 1;
            }
        }
        0
    }

    /// `checkselect(mask)`: true if something of type `mask` is selected, selecting at the
    /// cursor first when nothing is.
    pub fn checkselect(&mut self, mask: u16, ev: &mut dyn ExprEval) -> bool {
        if self.sel.is_empty() {
            self.select_at_cursor(mask, ev);
        }
        let n = self.sel.len();
        (0..n).any(|k| self.sel_type(k) & mask != 0)
    }

    /// `calcbbox(areawin->topinstance)`: recompute the current object's bounding box.
    pub fn calcbbox_top(&mut self, ev: &mut dyn ExprEval) {
        let t = self.top;
        self.calcbbox_inst(t, ev);
    }

    /// `calcbbox(inst)`
    pub fn calcbbox_inst(&mut self, r: InstRef, ev: &mut dyn ExprEval) {
        match r {
            InstRef::Page(p) => rxc_text::bbox::calcbbox_page(&mut self.doc, p, ev),
            InstRef::Elem { parent, handle } => {
                let Some(i) = self.index_of(parent, handle) else {
                    return;
                };
                let inst = self
                    .doc
                    .obj(parent)
                    .and_then(|o| o.parts.get(i))
                    .and_then(|e| e.as_instance())
                    .cloned();
                if let Some(mut inst) = inst {
                    rxc_text::bbox::calcbboxvalues_inst(&mut self.doc, &mut inst, ev);
                    if let Some(Kind::Instance(slot)) = self
                        .doc
                        .obj_mut(parent)
                        .and_then(|o| o.parts.get_mut(i))
                        .map(|e| &mut e.kind)
                    {
                        *slot = inst;
                    }
                }
            }
            InstRef::Lib { lib, idx } => {
                let inst = self
                    .doc
                    .libs
                    .get(lib)
                    .and_then(|l| l.instlist.get(idx))
                    .map(|x| x.0.clone());
                if let Some(mut inst) = inst {
                    rxc_text::bbox::calcbboxvalues_inst(&mut self.doc, &mut inst, ev);
                    if let Some(slot) = self
                        .doc
                        .libs
                        .get_mut(lib)
                        .and_then(|l| l.instlist.get_mut(idx))
                    {
                        slot.0 = inst;
                    }
                }
            }
            InstRef::LibPage(lib) => {
                if let Some(o) = self.doc.libs.get(lib).and_then(|l| l.page) {
                    rxc_text::bbox::calcbboxvalues(&mut self.doc, o, ev);
                }
            }
        }
    }

    /// `incr_changes`
    pub fn incr_changes(&mut self, obj: ObjId) {
        if let Some(o) = self.doc.obj_mut(obj) {
            o.changes = o.changes.wrapping_add(1);
        }
    }

    /// `u2u_snap`
    // Ported from xcircuit src/functions.c (u2u_snap)
    pub fn snap(&self, p: Point) -> Point {
        if !self.settings.snapto {
            return p;
        }
        let ss = self
            .doc
            .pages
            .get(self.doc.page)
            .map(|p| p.snapspace)
            .unwrap_or(16.0);
        if ss == 0.0 || !ss.is_finite() {
            return p;
        }
        let f = |v: i16| -> i16 {
            let t = v as f32 / ss;
            let ti = if t > 0.0 {
                (t + 0.5) as i32 as f32
            } else {
                (t - 0.5) as i32 as f32
            };
            let mut r = ti * ss;
            r += if r > 0.0 { 0.5 } else { -0.5 };
            rxc_geom::to_short(r as i32 as f64)
        };
        Point::new(f(p.x), f(p.y))
    }

    /// `printname`: show the current object name in the page-name window.
    pub fn printname(&mut self) {
        let name = self
            .top_obj()
            .map(|o| self.doc.name(o).to_string())
            .unwrap_or_default();
        let page = self.doc.page;
        let edit = if self.stack.is_empty() && matches!(self.top, InstRef::Page(_)) {
            String::new()
        } else {
            "Editing: ".to_string()
        };
        self.wnprintf(format!("{edit}{name} (p. {})", page + 1));
    }

    /// `refresh`: redraw (in batch mode only the page-name window changes).
    pub fn refresh(&mut self) {
        self.printname();
    }
}

/// Cheap equality of two documents (objects, pages, libraries, colors, technologies).
/// Whether the document content differs (ignoring which page is shown).
pub(crate) fn content_changed(a: &Doc, b: &Doc) -> bool {
    a.objects != b.objects
        || a.pages != b.pages
        || a.libs != b.libs
        || a.colors != b.colors
        || a.technologies != b.technologies
        || a.images != b.images
}

fn docs_equal(a: &Doc, b: &Doc) -> bool {
    a.objects == b.objects
        && a.pages == b.pages
        && a.libs == b.libs
        && a.colors == b.colors
        && a.technologies == b.technologies
        && a.page == b.page
        && a.images == b.images
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    use std::path::PathBuf;

    pub fn env() -> Env {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        Env {
            lib_dirs: vec![here.join("../../runtime/lib")],
        }
    }

    pub fn fixture() -> String {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        here.join("../../reference/corpus/cases/case_hier.ps")
            .to_string_lossy()
            .into_owned()
    }

    /// An engine with the fixture loaded on page 1.
    pub fn engine() -> Engine {
        let mut e = Engine::new(env());
        let f = fixture();
        let r = e.load_file(&f, &mut rxc_model::params::NoEval);
        assert!(r.is_ok(), "{r:?}");
        e
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use rxc_model::params::NoEval;

    #[test]
    fn startup_and_load() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        assert_eq!(e.doc.name(o), "inv");
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 12);
        let h = e.handles(o);
        assert_eq!(h.len(), 12);
        assert_eq!(e.index_of(o, h[3]), Some(3));
    }

    #[test]
    fn atomic_restores_on_error() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        let r: EResult<()> = e.atomic("x", Undo::Record, |e| {
            e.remove_parts(o, &[0, 1]);
            Err("fail".into())
        });
        assert!(r.is_err());
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 12);
        assert_eq!(e.history_len(), (0, 0));
    }

    #[test]
    fn undo_steps_share_what_did_not_change() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        e.doc.images.push(Image {
            filename: "x".into(),
            width: 1,
            height: 1,
            rgb: vec![0; 3].into(),
            refcount: 1,
        });
        e.handles(o);
        e.atomic("color", Undo::Record, |e| {
            e.doc.objects[o.0].parts[0].color = 7;
            // touched, but left as it was
            e.doc.objects[0].changes += 1;
            e.doc.objects[0].changes -= 1;
            Ok(())
        })
        .unwrap();
        let old = &e.undo[0];
        let own: Vec<usize> = (0..e.doc.objects.len())
            .filter(|&i| !Shared::same(&e.doc.objects[i], &old.doc.objects[i]))
            .collect();
        assert_eq!(own, [o.0]);
        assert!(Shared::same(&e.doc.fonts, &old.doc.fonts));
        assert!(Shared::same(&e.doc.fontlib, &old.doc.fontlib));
        assert!(Shared::same(&e.doc.images[0].rgb, &old.doc.images[0].rgb));
        assert!(Shared::same(&e.ids, &old.ids));
    }

    #[test]
    fn the_undo_limit() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        let color = |e: &Engine| e.doc.obj(o).unwrap().parts[0].color;
        let paint = |e: &mut Engine, c: i32| {
            e.atomic("color", Undo::Record, |e| {
                e.doc.obj_mut(o).unwrap().parts[0].color = c;
                Ok(())
            })
            .unwrap()
        };
        assert_eq!(e.undo_limit(), 10);
        for c in 1..=15 {
            paint(&mut e, c);
        }
        assert_eq!((e.history_len(), e.changes_recorded()), ((10, 0), 15));
        // fewer: the oldest steps go, on both sides
        for _ in 0..4 {
            e.undo();
        }
        assert_eq!((e.history_len(), color(&e)), ((6, 4), 11));
        e.set_undo_limit(8).unwrap();
        assert_eq!(e.history_len(), (6, 2));
        e.redo();
        assert_eq!(color(&e), 12);
        e.set_undo_limit(3).unwrap();
        assert_eq!(e.history_len(), (3, 0));
        while e.undo() {}
        assert_eq!(color(&e), 9);
        for n in [0, 31] {
            assert!(e.set_undo_limit(n).unwrap_err().contains("1 to 30"));
        }
        assert_eq!(e.undo_limit(), 3);
        e.set_undo_limit(1).unwrap();
        paint(&mut e, 1);
        paint(&mut e, 2);
        assert!(e.undo() && !e.undo());
        assert_eq!(color(&e), 1);
        e.set_undo_limit(30).unwrap();
        for c in 3..=50 {
            paint(&mut e, c);
        }
        assert_eq!(e.history_len().0, 30);
    }

    #[test]
    fn undo_redo() {
        let mut e = engine();
        let o = e.top_obj().unwrap();
        e.atomic("del", Undo::Record, |e| {
            e.remove_parts(o, &[0]);
            Ok(())
        })
        .unwrap();
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 11);
        assert!(e.undo());
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 12);
        assert!(e.redo());
        assert_eq!(e.doc.obj(o).unwrap().parts.len(), 11);
        assert!(!e.redo());
        let _ = NoEval;
    }

    #[test]
    fn snap_grid() {
        let e = engine();
        assert_eq!(e.snap(Point::new(7, -9)), Point::new(0, -16));
        assert_eq!(e.snap(Point::new(25, 40)), Point::new(32, 48));
    }
}
