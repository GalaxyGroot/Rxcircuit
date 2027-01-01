// SPDX-License-Identifier: MIT
//! Interactive editing tools: the event modes of the C program as window-independent
//! state machines.
//!
//! Ported from xcircuit src/events.c (keyhandler, buttonhandler, makepress, eventdispatch,
//! functiondispatch, compatible_function, continue_op, finish_op, copy_op, drag,
//! poly_edit_op, edit, pathedit, path_op, snapelement, setsnap, panbutton),
//! src/keybindings.c (boundfunction), src/elements.c (startwire, wire_op, boxbutton,
//! trackbox, trackwire, arcbutton, trackarc, splinebutton, trackelement, textbutton,
//! labeltext, reanchor, drawdot, findconstrained, updatepath), src/selection.c
//! (recurse_select_element, recurselect, genselectelement, pathselect, selectarea,
//! areaelement, test_insideness, startselect, trackselarea, addcycle, advancecycle,
//! makerefcycle, removecycle) and src/functions.c (manhattanize, UGetRescaleBox).
//!
//! # Model
//!
//! A UI translates its mouse and keyboard events into [`ToolEvent`]s in user (drawing)
//! coordinates and calls [`Engine::tool_event`]. Exactly as in the C program, buttons
//! and keys go through the key binding table ([`crate::keys`]): a button press becomes
//! the key state `ButtonN` (plus modifiers), a press held long enough becomes
//! `Hold_ButtonN`, and the bound function compatible with the current event mode runs
//! ([`Engine::function`]). [`Engine::tool_start`] starts a tool directly and
//! [`Engine::set_button1`] binds a tool to the left button (the C toolbar's
//! `xcircuit::button1action`).
//!
//! While an operation runs (a wire being drawn, a drag-move, a point edit), the
//! elements live in the current object as in the C program, so a renderer just draws
//! the document; [`ToolResult::preview`] adds what the C program draws on top (rubber
//! band boxes, edit points, the text cursor). Each finished operation is recorded as
//! exactly one undo step; a cancelled one restores the document as it was and records
//! nothing (decision D6).

mod attach;
mod catalog;
mod draw;
mod select;
#[cfg(test)]
mod tests;
mod text;

use crate::text::{FontChange, TextKey};
use crate::{
    keys, Engine, Undo, ALL_TYPES, CATALOG_MODE, COPY_MODE, ETEXT_MODE, EVENT_MODES, KEYOVERRIDE,
    MOVE_MODE, NORMAL_MODE, TEXT_MODE,
};
use rxc_model::params::ExprEval;
use rxc_model::StringPart;
use rxc_model::*;

pub use draw::Cyc;

// Event modes not named in the crate root (`xcircuit.h` enum order).
pub const UNDO_MODE: usize = 1;
pub const PAN_MODE: usize = 4;
pub const SELAREA_MODE: usize = 5;
pub const RESCALE_MODE: usize = 6;
pub const CATTEXT_MODE: usize = 8;
pub const FONTCAT_MODE: usize = 9;
pub const EFONTCAT_MODE: usize = 10;
pub const WIRE_MODE: usize = 12;
pub const BOX_MODE: usize = 13;
pub const ARC_MODE: usize = 14;
pub const SPLINE_MODE: usize = 15;
pub const EPOLY_MODE: usize = 17;
pub const EARC_MODE: usize = 18;
pub const ESPLINE_MODE: usize = 19;
pub const EPATH_MODE: usize = 20;
pub const EINST_MODE: usize = 21;
pub const ASSOC_MODE: usize = 22;
pub const CATMOVE_MODE: usize = 23;

/// Milliseconds a button must stay pressed to count as a "press" rather than a "tap"
/// (`PRESSTIME`). A UI sends [`ToolEvent::Hold`] when its timer expires.
pub const PRESSTIME_MS: u32 = 200;

// X modifier masks, shifted into the upper half of a key state (keybindings.c).
const SHIFT: i32 = 1 << 16;
const CAPSLOCK: i32 = 2 << 16;
const CTRL: i32 = 4 << 16;
const ALT: i32 = 8 << 16;
const HOLD: i32 = 64 << 16;
const BUTTONS: i32 = 0x1f00 << 16;

/// The window name used for the left-button tool binding ([`Engine::set_button1`]).
/// The engine has one drawing window: every window-specific binding applies to it.
pub const DRAW_WINDOW: &str = "drawing";

/// Keyboard modifiers of an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub caps: bool,
}

impl Mods {
    /// The X modifier state bits (`ShiftMask`, `LockMask`, `ControlMask`, `Mod1Mask`).
    fn state(&self) -> i32 {
        (self.shift as i32)
            | (self.caps as i32) << 1
            | (self.ctrl as i32) << 2
            | (self.alt as i32) << 3
    }
}

/// One input event, in user (drawing) coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolEvent {
    /// Mouse button `button` (1 = left, 2 = middle, 3 = right, 4/5 = wheel) pressed.
    Press {
        x: f64,
        y: f64,
        button: u8,
        mods: Mods,
    },
    /// Mouse button released.
    Release {
        x: f64,
        y: f64,
        button: u8,
        mods: Mods,
    },
    /// Pointer moved (with or without a button down).
    Motion { x: f64, y: f64 },
    /// The press timer ([`PRESSTIME_MS`]) expired with the button still down. Moving
    /// the pointer by more than a few pixels while a press is pending does the same.
    Hold,
    /// A key, by X keysym name ("a", "A", "Return", "BackSpace", "F19", "KP_Add").
    /// The pointer position is the one of the last positional event.
    Key { name: String, mods: Mods },
    /// Typed text (text modes only): each Latin-1 character is inserted.
    Text(String),
    /// Cancel the current operation (the "Cancel" function, normally Escape).
    Cancel,
    /// Finish the current operation (the mode's finishing function).
    Finish,
}

/// A tool that can be started directly or bound to the left button.
#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    Wire,
    Box,
    Arc,
    Spline,
    Text,
    PinLabel,
    GlobalPin,
    InfoLabel,
    Move,
    Copy,
    Edit,
    Delete,
    Select,
    Unselect,
    SelectArea,
    /// Rotate by the given degrees (C "Rotate" with value).
    Rotate(i16),
    FlipX,
    FlipY,
    Join,
    Unjoin,
    Rescale,
    /// Pan by dragging ("Pan" with value 6).
    Pan,
    Snap,
    Dot,
    /// Place an instance of the library object `name` at the pointer: it follows the
    /// pointer until a click places it; with `copy`, clicks keep placing copies until
    /// "Finish Copy" (the C library "Pop" / "Copy" from the catalog).
    Place {
        name: String,
        copy: bool,
    },
}

impl Tool {
    /// The key-binding function and value of this tool.
    pub fn function(&self) -> Option<(&'static str, i16)> {
        Some(match self {
            Tool::Wire => ("Wire", -1),
            Tool::Box => ("Box", -1),
            Tool::Arc => ("Arc", -1),
            Tool::Spline => ("Spline", -1),
            Tool::Text => ("Text", -1),
            Tool::PinLabel => ("Pin Label", -1),
            Tool::GlobalPin => ("Pin Global", -1),
            Tool::InfoLabel => ("Info Label", -1),
            Tool::Move => ("Move", -1),
            Tool::Copy => ("Copy", -1),
            Tool::Edit => ("Edit", -1),
            Tool::Delete => ("Delete", -1),
            Tool::Select => ("Select", -1),
            Tool::Unselect => ("Unselect", -1),
            Tool::SelectArea => ("Select Box", -1),
            Tool::Rotate(v) => ("Rotate", *v),
            Tool::FlipX => ("Flip X", -1),
            Tool::FlipY => ("Flip Y", -1),
            Tool::Join => ("Join", -1),
            Tool::Unjoin => ("Unjoin", -1),
            Tool::Rescale => ("Rescale", -1),
            Tool::Pan => ("Pan", 6),
            Tool::Snap => ("Snap", -1),
            Tool::Dot => ("Dot", -1),
            Tool::Place { .. } => return None,
        })
    }
}

/// Pointer shape the C program shows in the current state (`XDefineCursor`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Default,
    Cross,
    Arrow,
    Copy,
    Text,
    Edit,
    Hand,
}

/// The insertion point of the label being typed or edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextCursor {
    /// Index of the label in the current object's parts.
    pub label: usize,
    /// Text position (`areawin->textpos`): 1 is after the leading font change; every
    /// character and every control part counts as one position, including those of
    /// the parameter values the label shows.
    pub pos: usize,
    /// The script in effect at the cursor: 0 normal, 1 subscript, 2 superscript.
    pub script: u8,
    /// The line in effect at the cursor: 0 none, 1 underline, 2 overline.
    pub line_style: u8,
    /// The part of the label's own string at the cursor (for a position inside a
    /// parameter value: the parameter's `ParamStart`); None at the end of the string.
    pub part: Option<usize>,
    /// Whether the cursor is inside a parameter value (typing changes the parameter).
    pub in_param: bool,
    /// Character offset in the text part at the cursor (-1: the cursor is at a
    /// control part, not inside text).
    pub offset: i32,
    /// The cursor line as XCircuit draws it (`UDrawTextLine`): bottom and top end, in
    /// user coordinates of the current object.
    pub line: Option<[Point; 2]>,
    /// The other end of a text selection (`areawin->textend`), drawn the same way.
    pub end_line: Option<[Point; 2]>,
}

/// What a UI draws on top of the document for the current state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    /// Parts of the current object under construction, being edited or dragged (draw
    /// them highlighted, as the C program draws them in the select color).
    pub editing: Vec<usize>,
    /// The current edit point (point editing and element construction).
    pub edit_point: Option<Point>,
    /// The select-area rubber box (`SELAREA_MODE`).
    pub selbox: Option<[Point; 4]>,
    /// The rescale outline (`RESCALE_MODE`): the first selected element at its new size.
    pub rescale_box: Option<Vec<Point>>,
    /// Pan drag: from the grab point to the pointer (`PAN_MODE`).
    pub pan: Option<(Point, Point)>,
    /// Decoration lines (arc construction: center to edit point).
    pub lines: Vec<[Point; 2]>,
    pub text_cursor: Option<TextCursor>,
    pub cursor: CursorShape,
}

/// A function the engine leaves to the UI (view changes, dialogs, catalogs, netlist
/// output), with the value and pointer position it was invoked with.
#[derive(Clone, Debug, PartialEq)]
pub struct UiRequest {
    pub function: String,
    pub value: i16,
    pub at: Point,
    /// For a finished pan drag: how far the view should move (grab point minus release
    /// point, in user units).
    pub delta: Option<Point>,
}

/// The result of one event.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    /// Whether the event did something (false: unbound key, wrong mode, bad input).
    pub handled: bool,
    /// The event mode after the event (index into [`EVENT_MODES`]).
    pub mode: usize,
    pub preview: Preview,
    /// Move the pointer here (`checkwarp`: point editing jumps to the next edit point).
    pub warp: Option<Point>,
    pub requests: Vec<UiRequest>,
    /// An undo step was recorded by this event.
    pub committed: bool,
}

impl ToolResult {
    /// The name of the event mode (`xcircuit::eventmode`).
    pub fn mode_name(&self) -> &'static str {
        EVENT_MODES.get(self.mode).copied().unwrap_or("normal")
    }
}

/// Operations passed to the per-mode handlers (the `XCF_*` codes they test).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    /// The tool's start function (`XCF_Wire` in `wire_op`, `XCF_Copy` in `copy_op`).
    Start,
    Continue,
    FinishElement,
    Finish,
    CancelLast,
    Cancel,
    ContinueCopy,
    FinishCopy,
}

/// An operation in progress: the document before it, to restore on cancel and to record
/// as the undo step on completion.
#[derive(Clone)]
pub(crate) struct Live {
    pub(crate) obj: ObjId,
    pub(crate) saved: Box<Doc>,
    pub(crate) saved_sel: Vec<usize>,
    /// Number of parts of `obj` before the operation; parts from here on are new.
    pub(crate) base_len: usize,
    pub(crate) label: &'static str,
}

/// Interactive tool state kept between events (the C `areawin` fields used by the
/// event modes).
#[derive(Clone, Default)]
pub struct ToolState {
    pub(crate) live: Option<Live>,
    pub(crate) edit: Option<draw::EditData>,
    /// A button press waiting for "hold" or "tap": key state and position.
    pub(crate) pending: Option<(i32, Point)>,
    /// Key state of the held button (`pressmode`).
    pub(crate) pressmode: i32,
    /// Last pointer position (unsnapped).
    pub(crate) pointer: Option<Point>,
    /// `areawin->origin`
    pub(crate) origin: Point,
    pub(crate) saveratio: f64,
    /// Repeated-click selection cycling (`recurse_select_element` statics).
    pub(crate) pick: usize,
    pub(crate) saveselect: Vec<usize>,
    /// The view scale (`areawin->vscale`) for selection distances; None: the current
    /// object's saved view scale.
    pub view_scale: Option<f32>,
    pub(crate) warp: Option<Point>,
    pub(crate) requests: Vec<UiRequest>,
    pub(crate) committed: bool,
    /// The font shown by the open special-character chooser.
    pub(crate) special_font: Option<i32>,
    /// Points of selected elements inside a selection box (`addcycle` in
    /// `areaelement`), per part index: one list, or one per path part.
    pub(crate) selcycles: std::collections::HashMap<usize, Vec<Vec<Cyc>>>,
    /// The cycles of the other selected elements during a multiple-element edit.
    pub(crate) edit_others: std::collections::HashMap<usize, Vec<Vec<Cyc>>>,
    /// The element points are attached to (`areawin->attachto`), a part index.
    pub(crate) attachto: Option<usize>,
    /// Wire points on the pins of moved elements (pin attachment): (part, point).
    pub(crate) pincycles: Vec<(usize, usize)>,
    /// A library move in progress (`CATMOVE_MODE`).
    pub(crate) catmove: Option<catalog::CatMove>,
}

/// Convert event coordinates to a user-space point (`window_to_user`): rounded, clamped
/// to the 16-bit coordinate range; None for NaN or infinite input.
pub fn to_user(x: f64, y: f64) -> Option<Point> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let c = |v: f64| v.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
    Some(Point::new(c(x), c(y)))
}

/// Modes in which typed characters go into the label being edited.
fn text_mode(m: usize) -> bool {
    m == TEXT_MODE || m == ETEXT_MODE || m == CATTEXT_MODE
}

impl Engine {
    // ------------------------------------------------------------------ public API

    /// Process one input event and report what to draw.
    pub fn tool_event(&mut self, ev: ToolEvent, eval: &mut dyn ExprEval) -> ToolResult {
        let before = self.changes_recorded();
        self.tool.warp = None;
        self.tool.requests.clear();
        self.tool.committed = false;
        let handled = self.tool_event_inner(ev, eval);
        self.tool_result(handled, before, eval)
    }

    /// Start a tool at user position (`x`, `y`), as if its key-binding function had
    /// been invoked there. Returns `handled == false` if the tool is not available in
    /// the current event mode.
    pub fn tool_start(
        &mut self,
        tool: &Tool,
        x: f64,
        y: f64,
        eval: &mut dyn ExprEval,
    ) -> ToolResult {
        let before = self.changes_recorded();
        self.tool.warp = None;
        self.tool.requests.clear();
        self.tool.committed = false;
        let handled = match to_user(x, y) {
            None => false,
            Some(p) => {
                self.pointer_motion(p, eval);
                match tool {
                    Tool::Place { name, copy } => self.place_instance(name, *copy, p, eval),
                    _ => match tool.function() {
                        Some((f, v)) => self.invoke(f, v, p, eval),
                        None => false,
                    },
                }
            }
        };
        self.tool_result(handled, before, eval)
    }

    /// Run a key-binding function by name (with its value) at the last pointer
    /// position, if it is compatible with the current event mode.
    pub fn function(&mut self, name: &str, value: i16, eval: &mut dyn ExprEval) -> ToolResult {
        let before = self.changes_recorded();
        self.tool.warp = None;
        self.tool.requests.clear();
        self.tool.committed = false;
        let p = self.tool.pointer.unwrap_or(self.cursor);
        let handled = self.invoke(name, value, p, eval);
        self.tool_result(handled, before, eval)
    }

    /// Dispatch a key by name through the bindings (a shortcut for
    /// [`ToolEvent::Key`] after moving the pointer to (`x`, `y`)).
    pub fn key(&mut self, name: &str, x: f64, y: f64, eval: &mut dyn ExprEval) -> ToolResult {
        if let Some(p) = to_user(x, y) {
            self.pointer_motion(p, eval);
        }
        self.tool_event(
            ToolEvent::Key {
                name: name.to_string(),
                mods: Mods::default(),
            },
            eval,
        )
    }

    /// Bind `tool` to the left button (replacing the previous left-button tool), as the
    /// C toolbar does with `bindkey <window> Button1 <function>`.
    pub fn set_button1(&mut self, tool: &Tool) -> bool {
        let Some((f, v)) = tool.function() else {
            return false;
        };
        self.ensure_bindings();
        let b1 = keys::string_to_key("Button1");
        self.keys
            .list
            .retain(|b| !(b.keywstate == b1 && b.window.is_some()));
        self.keys
            .add(Some(DRAW_WINDOW), b1, keys::string_to_func(f, None), v);
        true
    }

    /// Cancel any operation in progress (the document returns to its state before it).
    pub fn tool_cancel(&mut self, eval: &mut dyn ExprEval) -> ToolResult {
        self.tool_event(ToolEvent::Cancel, eval)
    }

    /// Set the view scale used for pick distances (`areawin->vscale`).
    pub fn tool_set_view_scale(&mut self, scale: f32) {
        self.tool.view_scale = (scale.is_finite() && scale > 0.0).then_some(scale);
    }

    /// The preview of the current state (what [`ToolResult::preview`] reports).
    pub fn tool_preview(&mut self, eval: &mut dyn ExprEval) -> Preview {
        self.preview(eval)
    }

    /// Whether an operation (a live document change) is in progress.
    pub fn tool_active(&self) -> bool {
        self.tool.live.is_some()
    }

    // ------------------------------------------------------------------ event handling

    fn tool_result(&mut self, handled: bool, before: u64, eval: &mut dyn ExprEval) -> ToolResult {
        // A tool whose document state was changed underneath it (another command, undo)
        // is abandoned rather than allowed to write into the wrong place.
        if self.tool.live.is_some() && !self.live_valid() {
            self.abandon();
        }
        self.sync_highlights();
        let committed = self.tool.committed || self.changes_recorded() > before;
        ToolResult {
            handled,
            mode: self.eventmode,
            preview: self.preview(eval),
            warp: self.tool.warp,
            requests: std::mem::take(&mut self.tool.requests),
            committed,
        }
    }

    /// Rxcircuit: Escape puts the Pan tool away, so the left button
    /// does what it did at the start.
    fn leaves_pan_tool(&mut self, ev: &ToolEvent) -> bool {
        let leaving = match ev {
            ToolEvent::Cancel => true,
            ToolEvent::Key { name, .. } => name == "Escape",
            _ => false,
        };
        leaving && self.is_pan_tool(keys::string_to_key("Button1"))
    }

    fn tool_event_inner(&mut self, ev: ToolEvent, eval: &mut dyn ExprEval) -> bool {
        if self.leaves_pan_tool(&ev) {
            if self.eventmode == PAN_MODE {
                self.tool.pressmode = 0;
                self.invoke("Cancel", -1, self.cursor, eval);
            }
            let b1 = keys::string_to_key("Button1");
            self.keys
                .list
                .retain(|b| !(b.keywstate == b1 && b.window.is_some()));
            return true;
        }
        match ev {
            ToolEvent::Press { x, y, button, mods } => {
                let Some(p) = to_user(x, y) else { return false };
                self.pointer_motion(p, eval);
                let ks = button_state(button, mods);
                if ks == 0 {
                    return false;
                }
                // Rxcircuit: the Pan tool drags from the press on; a held press is not
                // taken for the "hold" gesture
                if self.eventmode == NORMAL_MODE && self.is_pan_tool(ks) {
                    self.tool.pressmode = ks;
                    return self.eventdispatch(ks, p, eval);
                }
                // keyhandler: a binding of the "hold" key state starts the press timer
                if self.globals.hold && self.boundfunction(ks | HOLD).is_some() {
                    self.tool.pending = Some((ks, p));
                    return true;
                }
                self.eventdispatch(ks, p, eval)
            }
            ToolEvent::Hold => self.makepress(eval),
            ToolEvent::Motion { x, y } => {
                let Some(p) = to_user(x, y) else { return false };
                if let Some((_, pp)) = self.tool.pending {
                    let lim = (4.0 / self.view_scale()).max(1.0);
                    let d = (((p.x as f32 - pp.x as f32).powi(2))
                        + ((p.y as f32 - pp.y as f32).powi(2)))
                    .sqrt();
                    if d > lim {
                        self.makepress(eval);
                    }
                }
                self.pointer_motion(p, eval);
                true
            }
            ToolEvent::Release { x, y, button, mods } => {
                let Some(p) = to_user(x, y) else { return false };
                let ks = button_state(button, mods);
                if let Some((pks, pp)) = self.tool.pending.take() {
                    // A "tap": dispatch the plain key state at the press position.
                    self.pointer_motion(p, eval);
                    let r = self.eventdispatch(pks, pp, eval);
                    if self.eventmode == NORMAL_MODE {
                        self.unhighlight();
                    }
                    return r;
                }
                self.pointer_motion(p, eval);
                // a click without a drag leaves panning on, until a second click
                if self.eventmode == PAN_MODE && self.tool.pressmode != 0 {
                    let o = self.tool.origin;
                    let d =
                        (f32::from(p.x) - f32::from(o.x)).hypot(f32::from(p.y) - f32::from(o.y));
                    if d <= (4.0 / self.view_scale()).max(1.0) {
                        self.tool.pressmode = 0;
                    }
                }
                let r = if self.tool.pressmode != 0
                    && (ks & BUTTONS) == (self.tool.pressmode & BUTTONS)
                {
                    self.tool.pressmode = 0;
                    self.finish_op(Op::Finish, p, eval);
                    true
                } else {
                    false
                };
                // releasebutton: return any highlighted network to normal
                if self.eventmode == NORMAL_MODE {
                    self.unhighlight();
                }
                r
            }
            ToolEvent::Key { name, mods } => {
                let p = self.tool.pointer.unwrap_or(self.cursor);
                let ks = key_state(&name, mods);
                if ks <= 0 {
                    self.wprintf(format!("Key '{name}' is not bound to a macro"));
                    return false;
                }
                self.eventdispatch(ks, p, eval)
            }
            ToolEvent::Text(s) => {
                if !text_mode(self.eventmode) {
                    return false;
                }
                let mut any = false;
                for c in s.chars() {
                    let v = c as u32;
                    if (32..256).contains(&v) && self.tool_labeltext(TextKey::Char(v as u8), eval) {
                        any = true;
                    }
                }
                any
            }
            ToolEvent::Cancel => {
                let p = self.tool.pointer.unwrap_or(self.cursor);
                self.tool.pending = None;
                self.tool.pressmode = 0;
                self.invoke("Cancel", -1, p, eval)
            }
            ToolEvent::Finish => {
                let p = self.tool.pointer.unwrap_or(self.cursor);
                let f = match self.eventmode {
                    TEXT_MODE | ETEXT_MODE => "Text Return",
                    WIRE_MODE | BOX_MODE | ARC_MODE | SPLINE_MODE | EPOLY_MODE | EARC_MODE
                    | ESPLINE_MODE | EPATH_MODE => "Finish Element",
                    COPY_MODE => "Finish Copy",
                    MOVE_MODE | SELAREA_MODE | RESCALE_MODE | PAN_MODE | CATMOVE_MODE => "Finish",
                    _ => return false,
                };
                self.invoke(f, -1, p, eval)
            }
        }
    }

    /// `makepress`: the pending press became a "hold".
    fn makepress(&mut self, eval: &mut dyn ExprEval) -> bool {
        let Some((ks, p)) = self.tool.pending.take() else {
            return false;
        };
        self.tool.pressmode = ks;
        self.eventdispatch(ks | HOLD, p, eval)
    }

    /// Pointer motion: the tracking handler of the current mode (`trackwire`,
    /// `trackbox`, `trackarc`, `trackelement`, `drag`, `trackselarea`, ...).
    pub(crate) fn pointer_motion(&mut self, p: Point, eval: &mut dyn ExprEval) {
        self.tool.pointer = Some(p);
        self.cursor = p;
        if self.tool.live.is_some() && !self.live_valid() {
            self.abandon();
            return;
        }
        match self.eventmode {
            WIRE_MODE => self.trackwire(p),
            BOX_MODE => self.trackbox(p),
            ARC_MODE | EARC_MODE => self.trackarc(p),
            SPLINE_MODE | ESPLINE_MODE | EPOLY_MODE | EPATH_MODE => self.trackelement(p),
            MOVE_MODE | COPY_MODE => self.drag(p),
            CATMOVE_MODE => self.catdrag(p),
            SELAREA_MODE | RESCALE_MODE | PAN_MODE => self.save = p,
            _ => {}
        }
        let _ = eval;
    }

    // ------------------------------------------------------------------ bindings

    /// Use the 2-button (`xcircuit -2`) or 3-button mouse bindings; the C defaults are
    /// installed first if they are not yet.
    pub fn set_two_button_mouse(&mut self, two_button: bool) {
        self.ensure_bindings();
        self.keys.set_mouse_buttons(two_button);
    }

    /// The bindings a fresh session starts with: the C defaults with the mouse-button
    /// set chosen last. The user's changes are the difference from these.
    pub fn default_key_bindings(&self) -> keys::KeyBindings {
        keys::KeyBindings::defaults_for(self.keys.two_button)
    }

    /// Go back to [`Engine::default_key_bindings`] for all windows, in their original
    /// order (window-specific bindings, as the left-button tool, stay).
    pub fn reset_key_bindings(&mut self) {
        self.ensure_bindings();
        let mut list: Vec<keys::Binding> = self
            .keys
            .list
            .iter()
            .filter(|b| b.window.is_some())
            .cloned()
            .collect();
        list.extend(self.default_key_bindings().list);
        self.keys.list = list;
    }

    /// Install the C default bindings under any bindings made so far, once (as the
    /// `bindkey` command does), unless `bindkey override` was given.
    pub(crate) fn ensure_bindings(&mut self) {
        if self.flags & KEYOVERRIDE == 0 {
            let mut list = keys::KeyBindings::defaults().list;
            list.extend(self.keys.list.iter().cloned());
            self.keys.list = list;
            self.flags |= KEYOVERRIDE;
        }
    }

    /// `boundfunction`: the function bound to a key state that is compatible with the
    /// current event mode. A window-specific binding wins; among bindings for all
    /// windows, the last one in the list (the first one made) wins.
    // Ported from xcircuit src/keybindings.c (boundfunction)
    pub(crate) fn boundfunction(&mut self, keywstate: i32) -> Option<(i32, i16)> {
        self.ensure_bindings();
        let mut temp = None;
        for b in &self.keys.list {
            if b.keywstate == keywstate && b.function >= 0 && self.compatible_function(b.function) {
                if b.window.is_some() {
                    return Some((b.function, b.value));
                }
                temp = Some((b.function, b.value));
            }
        }
        temp
    }

    /// `compatible_function`: whether the function can run in the current event mode.
    // Ported from xcircuit src/events.c (compatible_function)
    pub fn compatible_function(&self, function: i32) -> bool {
        compatible_in_mode(function, self.eventmode)
    }

    /// Run function `name` if it is compatible with the current mode.
    fn invoke(&mut self, name: &str, value: i16, p: Point, eval: &mut dyn ExprEval) -> bool {
        let f = keys::string_to_func(name, None);
        if f < 0 {
            self.wprintf(format!("Error:  \"{name}\" is not a known function!"));
            return false;
        }
        if !self.compatible_function(f) {
            return false;
        }
        self.functiondispatch(f, value, p, eval)
    }

    /// `eventdispatch`: run the function bound to a key state; printable characters go
    /// into the label being edited in the text modes.
    // Ported from xcircuit src/events.c (eventdispatch)
    fn eventdispatch(&mut self, keywstate: i32, p: Point, eval: &mut dyn ExprEval) -> bool {
        if keywstate == -1 {
            return false;
        }
        let bound = self.boundfunction(keywstate);
        if (32..256).contains(&keywstate) && text_mode(self.eventmode) {
            let special = bound.map(|b| b.0) == Some(keys::string_to_func("Special", None));
            let latex = self
                .sel
                .first()
                .copied()
                .and_then(|i| self.part_ref(i))
                .and_then(|e| e.as_label())
                .is_some_and(|l| l.anchor & LATEXLABEL != 0);
            if (!special || latex) && self.eventmode != CATTEXT_MODE {
                return self.tool_labeltext(TextKey::Char(keywstate as u8), eval);
            }
        }
        match bound {
            Some((f, v)) => self.functiondispatch(f, v, p, eval),
            None => {
                let s = keys::key_to_string(keywstate);
                self.wprintf(format!("Key '{s}' is not bound to a macro"));
                false
            }
        }
    }

    fn request(&mut self, function: &str, value: i16, at: Point) -> bool {
        self.tool.requests.push(UiRequest {
            function: function.to_string(),
            value,
            at,
            delta: None,
        });
        true
    }

    /// `functiondispatch`: run a key-binding function at user position `p`.
    // Ported from xcircuit src/events.c (functiondispatch)
    fn functiondispatch(
        &mut self,
        function: i32,
        value: i16,
        p: Point,
        eval: &mut dyn ExprEval,
    ) -> bool {
        match self.eventmode {
            MOVE_MODE | COPY_MODE => self.save = self.snap(p),
            NORMAL_MODE => self.save = p,
            _ => {}
        }
        let Some(name) = keys::func_to_string(function) else {
            return false;
        };
        let handled = match name {
            "Page" => {
                if value <= 0 || value as usize > self.doc.pages.len() {
                    self.wprintf(format!("Page {value} out of range."));
                    false
                } else {
                    self.new_page(value as usize - 1).is_ok()
                }
            }
            "Anchor" => self.reanchor(value, eval),
            "Superscript" => self.tool_labeltext(TextKey::Insert(StringPart::Superscript), eval),
            "Subscript" => self.tool_labeltext(TextKey::Insert(StringPart::Subscript), eval),
            "Normalscript" => self.tool_labeltext(TextKey::Insert(StringPart::NormalScript), eval),
            "Underline" => self.tool_labeltext(TextKey::Insert(StringPart::Underline), eval),
            "Overline" => self.tool_labeltext(TextKey::Insert(StringPart::Overline), eval),
            "Halfspace" => self.tool_labeltext(TextKey::Insert(StringPart::HalfSpace), eval),
            "Quarterspace" => self.tool_labeltext(TextKey::Insert(StringPart::QtrSpace), eval),
            "Tab Stop" => self.tool_labeltext(TextKey::Insert(StringPart::TabStop), eval),
            "Tab Forward" => self.tool_labeltext(TextKey::Insert(StringPart::TabForward), eval),
            "Tab Backward" => self.tool_labeltext(TextKey::Insert(StringPart::TabBackward), eval),
            "Linebreak" => self.tool_labeltext(TextKey::Insert(StringPart::Return(0)), eval),
            "Text Return" => self.tool_labeltext(TextKey::Return, eval),
            "Text Delete" => self.tool_labeltext(TextKey::Delete, eval),
            "Text Right" => self.tool_labeltext(TextKey::Right, eval),
            "Text Left" => self.tool_labeltext(TextKey::Left, eval),
            "Text Up" => self.tool_labeltext(TextKey::Up, eval),
            "Text Down" => self.tool_labeltext(TextKey::Down, eval),
            "Text Home" => self.tool_labeltext(TextKey::Home, eval),
            "Text End" => self.tool_labeltext(TextKey::End, eval),
            "Delete Point" | "Insert Point" | "Append Point" => self.poly_edit_op(name),
            "Parameterize Point" => self.parameterize_point(),
            "Next Point" => {
                self.path_op(Op::Continue, eval);
                true
            }
            "Rotate" => {
                let pos = self.save;
                self.rotate_flip(eval, |e, ev| e.rotate_selection(value as f32, pos, ev))
            }
            "Flip X" => {
                let pos = self.save;
                self.rotate_flip(eval, |e, ev| e.flip_selection(true, pos, ev))
            }
            "Flip Y" => {
                let pos = self.save;
                self.rotate_flip(eval, |e, ev| e.flip_selection(false, pos, ev))
            }
            "Snap" => self.snapelement(eval),
            "Snap To" => {
                self.settings.snapto = !self.settings.snapto;
                let s = if self.settings.snapto {
                    "Snap-to on"
                } else {
                    "Snap-to off"
                };
                self.wprintf(s);
                true
            }
            "Double Snap" => self.setsnap(1),
            "Halve Snap" => self.setsnap(-1),
            "Pop" => {
                if self.eventmode == NORMAL_MODE {
                    self.pop();
                    true
                } else {
                    self.request(name, value, p)
                }
            }
            "Push" => {
                if self.eventmode == NORMAL_MODE {
                    if self.sel.is_empty() {
                        self.select_element(OBJINST as i32, eval);
                    }
                    self.push(eval).is_ok()
                } else {
                    self.request(name, value, p)
                }
            }
            "Delete" => self.deletebutton(eval),
            "Select" => {
                if self.eventmode == CATALOG_MODE {
                    self.catalog_select(p)
                } else {
                    self.select_add_element(ALL_TYPES as i32, eval);
                    true
                }
            }
            "Unselect" => {
                self.select_add_element(-(ALL_TYPES as i32), eval);
                true
            }
            "Box" => self.boxbutton(p),
            "Arc" => self.arcbutton(p),
            "Spline" => self.splinebutton(p),
            "Wire" => {
                let s = self.snap(self.save);
                self.startwire(s)
            }
            "Text" => self.textbutton(0, p),
            "Pin Label" => self.textbutton(LOCAL, p),
            "Pin Global" => self.textbutton(GLOBAL, p),
            "Info Label" => self.textbutton(INFO, p),
            "Move" => self.start_move(eval),
            "Copy" | "Continue Copy" | "Finish Copy" => {
                let op = match name {
                    "Copy" => Op::Start,
                    "Continue Copy" => Op::ContinueCopy,
                    _ => Op::FinishCopy,
                };
                self.copy_op(op, p, eval)
            }
            "Join" => self
                .atomic("Join", Undo::Record, |e| {
                    e.join_selection(eval);
                    Ok(())
                })
                .is_ok(),
            "Unjoin" => self
                .atomic("Unjoin", Undo::Record, |e| {
                    e.unjoin_selection(eval);
                    Ok(())
                })
                .is_ok(),
            "Edit" => self.edit(p, eval),
            "Undo" => self.undo(),
            "Redo" => self.redo(),
            "Dashed" | "Dotted" | "Solid" => {
                let v = match name {
                    "Dashed" => DASHED,
                    "Dotted" => DOTTED,
                    _ => NORMAL,
                };
                self.atomic("Style", Undo::Record, |e| {
                    e.set_element_style(v, NOBORDER | DOTTED | DASHED, eval);
                    Ok(())
                })
                .is_ok()
            }
            "Dot" => {
                let s = self.snap(p);
                self.drawdot(s, eval)
            }
            "Rescale" => self.start_rescale(eval),
            "Select Box" => {
                self.eventmode = SELAREA_MODE;
                self.tool.origin = self.save;
                true
            }
            "Pan" => {
                if value == 6 {
                    if self.eventmode == PAN_MODE {
                        self.finish_op(Op::Finish, p, eval);
                    } else if self.eventmode == NORMAL_MODE {
                        self.eventmode = PAN_MODE;
                        self.save = p;
                        self.tool.origin = p;
                    }
                    true
                } else if value == 7 {
                    // choose the Pan tool; in the middle of drawing, center instead
                    if self.eventmode == NORMAL_MODE {
                        self.set_button1(&Tool::Pan)
                    } else {
                        self.request(name, 0, p)
                    }
                } else {
                    self.request(name, value, p)
                }
            }
            "Continue Element" => {
                if self.eventmode == MOVE_MODE
                    || self.eventmode == RESCALE_MODE
                    || self.eventmode == CATMOVE_MODE
                {
                    self.finish_op(Op::Finish, p, eval);
                } else {
                    self.continue_op(Op::Continue, p, eval);
                }
                true
            }
            "Finish Element" => {
                self.finish_op(Op::FinishElement, p, eval);
                true
            }
            "Cancel Last" => {
                self.finish_op(Op::CancelLast, p, eval);
                true
            }
            "Cancel" => {
                self.finish_op(Op::Cancel, p, eval);
                true
            }
            "Finish" => {
                if self.eventmode == CATALOG_MODE || self.eventmode == ASSOC_MODE {
                    self.request("Library Pop", value, p)
                } else {
                    self.finish_op(Op::Finish, p, eval);
                    true
                }
            }
            "Attach" => self.attach_to(eval),
            "Library Delete" => self.catalog_function(name, p, eval, Engine::catdelete),
            "Library Duplicate" => self.catalog_function(name, p, eval, Engine::copycat),
            "Library Hide" => self.catalog_function(name, p, eval, Engine::cathide),
            "Library Virtual Copy" => self.catalog_function(name, p, eval, Engine::catvirtualcopy),
            "Library Move" => self.start_catmove(p),
            "Next Library" => self.changecat(eval),
            "Exchange" => self
                .atomic("Exchange", Undo::Record, |e| Ok(e.exchange(eval)))
                .unwrap_or(false),
            "Virtual Copy" => self
                .atomic("Virtual Copy", Undo::Record, |e| Ok(e.copyvirtual(eval)))
                .unwrap_or(false),
            "Swap" => {
                self.swapschem(false, None, None, eval);
                true
            }
            "Connectivity" => {
                self.connectivity(eval);
                true
            }
            "Nothing" => true,
            "Text Split" => self.tool_labeltext(TextKey::Split, eval),
            "Text Delete Param" => self.tool_labeltext(TextKey::DeleteParam, eval),
            "Nextfont" | "Boldfont" | "Italicfont" | "Normalfont" | "ISO Encoding" => {
                let ch = match name {
                    "Nextfont" => FontChange::Family(value.max(0)),
                    "Boldfont" => FontChange::Style(1),
                    "Italicfont" => FontChange::Style(2),
                    "Normalfont" => FontChange::Style(0),
                    _ => FontChange::Encoding(2),
                };
                self.tool_change_font(ch, eval)
            }
            "Special" => self.dospecial(p, eval),
            "Graphic" | "Change Style" => {
                self.wprintf("Action not handled");
                false
            }
            // not dispatched by the C program either
            "Color" | "Reorder" | "Margin Stop" => false,
            // View changes, dialogs, catalogs and output are the UI's business.
            _ => self.request(name, value, p),
        };
        if self.globals.suspend != 2 {
            self.globals.suspend = -1;
        }
        handled
    }

    /// `continue_op`
    // Ported from xcircuit src/events.c (continue_op)
    fn continue_op(&mut self, op: Op, p: Point, eval: &mut dyn ExprEval) {
        if self.eventmode != EARC_MODE && self.eventmode != ARC_MODE {
            self.save = p;
        }
        match self.eventmode {
            COPY_MODE => {
                self.copy_op(op, p, eval);
            }
            WIRE_MODE => self.wire_op(op, p, eval),
            EPATH_MODE | EPOLY_MODE | ARC_MODE | EARC_MODE | SPLINE_MODE | ESPLINE_MODE => {
                self.path_op(op, eval)
            }
            BOX_MODE => self.finish_op(Op::FinishElement, p, eval),
            _ => {}
        }
    }

    /// `finish_op`: finish or cancel the operation of the current mode.
    // Ported from xcircuit src/events.c (finish_op)
    pub(crate) fn finish_op(&mut self, op: Op, p: Point, eval: &mut dyn ExprEval) {
        if self.eventmode != EARC_MODE && self.eventmode != ARC_MODE {
            self.save = p;
        }
        match self.eventmode {
            EPATH_MODE | BOX_MODE | EPOLY_MODE | ARC_MODE | EARC_MODE | SPLINE_MODE
            | ESPLINE_MODE => self.path_op(op, eval),
            WIRE_MODE => self.wire_op(op, p, eval),
            COPY_MODE => {
                self.copy_op(op, p, eval);
            }
            CATMOVE_MODE => {
                let cancel = op == Op::Cancel;
                self.finish_catmove(cancel, p, eval);
            }
            FONTCAT_MODE | EFONTCAT_MODE => {
                // the character chooser was closed without a choice
                self.special_char(None, eval);
            }
            TEXT_MODE => {
                if op == Op::Cancel {
                    self.live_cancel();
                    self.unselect_all();
                    self.eventmode = NORMAL_MODE;
                } else {
                    self.tool_labeltext(TextKey::Return, eval);
                }
            }
            ETEXT_MODE => {
                if op == Op::Cancel {
                    self.live_cancel();
                    self.unselect_all();
                    self.eventmode = NORMAL_MODE;
                } else {
                    self.tool_labeltext(TextKey::Return, eval);
                }
                self.textend = 0;
            }
            MOVE_MODE => {
                self.save = self.snap(self.save);
                if op == Op::Cancel {
                    self.live_cancel();
                    self.sel.clear();
                } else {
                    self.live_commit(&[], eval);
                    self.unselect_all();
                }
            }
            RESCALE_MODE => {
                if op != Op::Cancel {
                    let corner = self.save;
                    let (fscale, _) = self.rescale_box(corner, eval);
                    if fscale != 0.0 && fscale.is_finite() {
                        let _ = self.atomic("Rescale", Undo::Record, |e| {
                            e.elementrescale(fscale, eval);
                            Ok(())
                        });
                    }
                }
                self.eventmode = NORMAL_MODE;
            }
            SELAREA_MODE => {
                let o = self.tool.origin;
                let s = self.save;
                if o == s {
                    self.select_add_element(ALL_TYPES as i32, eval);
                } else {
                    let boxpts = [o, Point::new(s.x, o.y), s, Point::new(o.x, s.y)];
                    if let Some(obj) = self.top_obj() {
                        self.selectarea(obj, &boxpts, 0, eval);
                    }
                }
            }
            PAN_MODE => {
                self.save = self.snap(self.save);
                if op != Op::Cancel {
                    let o = self.tool.origin;
                    let s = self.save;
                    self.tool.requests.push(UiRequest {
                        function: "Pan".into(),
                        value: 5,
                        at: s,
                        delta: Some(Point::new(o.x.wrapping_sub(s.x), o.y.wrapping_sub(s.y))),
                    });
                }
            }
            _ => {}
        }
        let m = self.eventmode;
        if m == NORMAL_MODE || m == MOVE_MODE || m == COPY_MODE {
            self.tool.attachto = None;
        }
        if m == SELAREA_MODE || m == PAN_MODE || m == MOVE_MODE {
            self.eventmode = NORMAL_MODE;
        } else if ![
            MOVE_MODE,
            EPATH_MODE,
            EPOLY_MODE,
            ARC_MODE,
            EARC_MODE,
            SPLINE_MODE,
            ESPLINE_MODE,
            WIRE_MODE,
            ETEXT_MODE,
            TEXT_MODE,
        ]
        .contains(&m)
        {
            self.unselect_all();
        }
    }

    // ------------------------------------------------------------------ live changes

    /// The parts of the current object, by reference.
    pub(crate) fn part_ref(&self, i: usize) -> Option<&Element> {
        let obj = match &self.tool.live {
            Some(l) => l.obj,
            None => {
                let o = match self.top {
                    crate::InstRef::Page(p) => self.doc.pages.get(p).and_then(|pg| pg.object()),
                    _ => None,
                };
                o.or_else(|| self.doc.top())?
            }
        };
        self.doc.obj(obj)?.parts.get(i).map(|e| &**e)
    }

    /// A part of the object of the operation in progress.
    pub(crate) fn live_part_mut(&mut self, i: usize) -> Option<&mut Element> {
        let obj = self.tool.live.as_ref()?.obj;
        self.doc.obj_mut(obj)?.parts.get_mut(i).map(|e| &mut **e)
    }

    /// The element being created or edited (`EDITPART`: the first selected part).
    pub(crate) fn editpart(&self) -> Option<usize> {
        self.sel.first().copied()
    }

    /// Start an operation that changes the current object.
    pub(crate) fn live_begin(&mut self, label: &'static str) -> bool {
        if !self.hierstack.is_empty() {
            self.unselect_all();
        }
        let Some(obj) = self.top_obj() else {
            return false;
        };
        let base_len = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        self.tool.live = Some(Live {
            obj,
            saved: Box::new(self.doc.state()),
            saved_sel: self.sel.clone(),
            base_len,
            label,
        });
        self.tool.edit = None;
        true
    }

    /// Whether the operation in progress still matches the document.
    pub(crate) fn live_valid(&mut self) -> bool {
        let Some(l) = &self.tool.live else {
            return false;
        };
        let (obj, base) = (l.obj, l.base_len);
        if self.top_obj() != Some(obj) {
            return false;
        }
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        n >= base && self.sel.iter().all(|&i| i < n)
    }

    /// Drop the operation without touching the document (it was changed elsewhere).
    fn abandon(&mut self) {
        self.tool.live = None;
        self.tool.edit = None;
        self.tool.pending = None;
        self.tool.pressmode = 0;
        self.sel.clear();
        if self.eventmode != CATALOG_MODE {
            self.eventmode = NORMAL_MODE;
        }
    }

    /// Restore the document as it was before the operation; no undo step.
    pub(crate) fn live_cancel(&mut self) {
        if !self.live_valid() {
            self.tool.live = None;
            self.tool.edit = None;
            return;
        }
        let Some(l) = self.tool.live.take() else {
            return;
        };
        self.tool.edit = None;
        let n = self.doc.obj(l.obj).map(|o| o.parts.len()).unwrap_or(0);
        if n > l.base_len {
            let idx: Vec<usize> = (l.base_len..n).collect();
            self.remove_parts(l.obj, &idx);
        }
        let log = std::mem::take(&mut self.doc.log);
        self.doc = *l.saved;
        self.doc.log = log;
        self.sel = l.saved_sel;
    }

    /// Record the operation as one undo step: the document is set back to its state
    /// before the operation and the changes (modified parts, then `remove`d parts, then
    /// new parts) are applied again inside [`Engine::atomic`]. Returns the indices of
    /// the new parts. Nothing is recorded if nothing changed.
    pub(crate) fn live_commit(&mut self, remove: &[usize], eval: &mut dyn ExprEval) -> Vec<usize> {
        if !self.live_valid() {
            self.tool.live = None;
            self.tool.edit = None;
            return Vec::new();
        }
        let Some(l) = self.tool.live.take() else {
            return Vec::new();
        };
        self.tool.edit = None;
        let obj = l.obj;
        let n = self.doc.obj(obj).map(|o| o.parts.len()).unwrap_or(0);
        let new_elems: Vec<Shared<Element>> = if n > l.base_len {
            let idx: Vec<usize> = (l.base_len..n).collect();
            self.remove_parts(obj, &idx)
                .into_iter()
                .map(|(_, e)| e)
                .collect()
        } else {
            Vec::new()
        };
        let cur = self
            .doc
            .obj(obj)
            .map(|o| o.parts.clone())
            .unwrap_or_default();
        let old = l
            .saved
            .obj(obj)
            .map(|o| o.parts.clone())
            .unwrap_or_default();
        let modified: Vec<(usize, Shared<Element>)> = cur
            .into_iter()
            .enumerate()
            .filter(|(i, e)| old.get(*i) != Some(e))
            .collect();
        let mut remove: Vec<usize> = remove.iter().copied().filter(|&i| i < l.base_len).collect();
        remove.sort_unstable();
        remove.dedup();
        // Changes outside the parts of `obj` (parameters edited through a label, other
        // objects, library pages, new objects): carried over as they are.
        let others = other_changes(&l.saved, &self.doc, obj);
        let log = std::mem::take(&mut self.doc.log);
        self.doc = *l.saved;
        self.doc.log = log;
        self.sel = l.saved_sel;
        if modified.is_empty() && new_elems.is_empty() && remove.is_empty() && others.is_none() {
            self.sel.clear();
            return Vec::new();
        }
        let before = self.changes_recorded();
        let r = self.atomic(l.label, Undo::Record, |e| {
            if let Some(o) = others {
                o.apply(&mut e.doc, obj);
            }
            for (i, el) in modified {
                if let Some(slot) = e.doc.obj_mut(obj).and_then(|o| o.parts.get_mut(i)) {
                    *slot = el;
                }
            }
            if !remove.is_empty() {
                e.sel.clear();
                e.remove_parts(obj, &remove);
            }
            let mut out = Vec::new();
            for el in new_elems {
                let (_, idx) = e.push_part(obj, el);
                out.push(idx);
            }
            e.calcbbox_top(eval);
            e.incr_changes(obj);
            Ok(out)
        });
        self.sel.clear();
        if self.changes_recorded() > before {
            self.tool.committed = true;
        }
        r.unwrap_or_default()
    }

    /// The view scale for pick distances.
    pub(crate) fn view_scale(&mut self) -> f32 {
        if let Some(v) = self.tool.view_scale {
            return v;
        }
        self.top_obj()
            .and_then(|o| self.doc.obj(o))
            .map(|o| o.viewscale)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.5)
    }

    /// Rotate or flip: on the selection (or the element at the pointer) as one undo
    /// step in the normal mode; live on the dragged elements in the move/copy modes.
    fn rotate_flip(
        &mut self,
        eval: &mut dyn ExprEval,
        f: impl FnOnce(&mut Engine, &mut dyn ExprEval),
    ) -> bool {
        if self.eventmode == MOVE_MODE || self.eventmode == COPY_MODE {
            if self.tool.live.is_none() || self.sel.is_empty() {
                return false;
            }
            f(self, eval);
            return true;
        }
        if self.eventmode != NORMAL_MODE {
            return false;
        }
        let pre = !self.sel.is_empty();
        if !pre {
            self.select_element(ALL_TYPES as i32, eval);
        }
        if self.sel.is_empty() {
            return false;
        }
        let r = self.atomic("Rotate", Undo::Record, |e| {
            f(e, eval);
            Ok(())
        });
        if !pre {
            self.unselect_all();
        }
        r.is_ok()
    }

    /// Whether `keywstate` is bound to panning by dragging ("Pan" with value 6).
    fn is_pan_tool(&mut self, keywstate: i32) -> bool {
        self.boundfunction(keywstate) == Some((keys::string_to_func("Pan", None), 6))
    }

    fn preview(&mut self, eval: &mut dyn ExprEval) -> Preview {
        let mut pv = Preview::default();
        let m = self.eventmode;
        pv.cursor = match m {
            WIRE_MODE | BOX_MODE => CursorShape::Cross,
            MOVE_MODE | SELAREA_MODE | RESCALE_MODE | ARC_MODE | SPLINE_MODE => CursorShape::Arrow,
            COPY_MODE => CursorShape::Copy,
            TEXT_MODE | ETEXT_MODE | CATTEXT_MODE => CursorShape::Text,
            EPOLY_MODE | EARC_MODE | ESPLINE_MODE | EPATH_MODE => CursorShape::Edit,
            PAN_MODE => CursorShape::Hand,
            // a hand while the left button pans
            NORMAL_MODE if self.is_pan_tool(keys::string_to_key("Button1")) => CursorShape::Hand,
            _ => CursorShape::Default,
        };
        if self.tool.live.is_some() {
            pv.editing = self.sel.clone();
        }
        match m {
            SELAREA_MODE => {
                let o = self.tool.origin;
                let s = self.save;
                pv.selbox = Some([o, Point::new(s.x, o.y), s, Point::new(o.x, s.y)]);
            }
            RESCALE_MODE => {
                let corner = self.save;
                let (_, pts) = self.rescale_box(corner, eval);
                if !pts.is_empty() {
                    pv.rescale_box = Some(pts);
                }
            }
            PAN_MODE => pv.pan = Some((self.tool.origin, self.save)),
            TEXT_MODE | ETEXT_MODE | FONTCAT_MODE | EFONTCAT_MODE => {
                if let Some(i) = self.editpart() {
                    pv.text_cursor = self.text_cursor(i, eval);
                }
            }
            WIRE_MODE | BOX_MODE => pv.edit_point = Some(self.save),
            ARC_MODE | EARC_MODE => {
                if let Some(Kind::Arc(a)) = self
                    .editpart()
                    .and_then(|i| self.part_ref(i))
                    .map(|e| &e.kind)
                {
                    let c = self
                        .tool
                        .edit
                        .as_ref()
                        .and_then(|d| d.cycles.first())
                        .and_then(|v| v.first())
                        .map(|c| c.number)
                        .unwrap_or(0);
                    let ep = draw::warparccycle(a, c);
                    pv.edit_point = Some(ep);
                    pv.lines.push([a.position, ep]);
                }
            }
            SPLINE_MODE | ESPLINE_MODE | EPOLY_MODE | EPATH_MODE => {
                pv.edit_point = self.edit_refpoint();
                if let Some(Kind::Spline(s)) = self
                    .editpart()
                    .and_then(|i| self.part_ref(i))
                    .map(|e| &e.kind)
                {
                    pv.lines.push([s.ctrl[0], s.ctrl[1]]);
                    pv.lines.push([s.ctrl[3], s.ctrl[2]]);
                }
            }
            _ => {}
        }
        pv
    }
}

/// Document changes outside the parts of one object (see [`Engine::live_commit`]).
pub(crate) struct OtherChanges {
    /// The object with its new fields (its parts are applied separately).
    own: Option<Object>,
    /// Other changed or new objects, by index.
    objects: Vec<(usize, Shared<Object>)>,
    pages: Option<Vec<Page>>,
    libs: Option<Vec<Shared<Library>>>,
    technologies: Option<Vec<Technology>>,
}

impl OtherChanges {
    fn apply(self, doc: &mut Doc, obj: ObjId) {
        if let Some(mut o) = self.own {
            if let Some(slot) = doc.obj_mut(obj) {
                o.parts = std::mem::take(&mut slot.parts);
                *slot = o;
            }
        }
        for (i, o) in self.objects {
            if let Some(slot) = doc.objects.get_mut(i) {
                *slot = o;
            } else if i == doc.objects.len() {
                doc.objects.push(o);
            }
        }
        if let Some(p) = self.pages {
            doc.pages = p;
        }
        if let Some(l) = self.libs {
            doc.libs = l;
        }
        if let Some(t) = self.technologies {
            doc.technologies = t;
        }
    }
}

/// What changed from `old` to `new` besides the parts of `obj`; None: nothing.
fn other_changes(old: &Doc, new: &Doc, obj: ObjId) -> Option<OtherChanges> {
    let own = match (old.obj(obj), new.obj(obj)) {
        (Some(a), Some(b)) => {
            let mut a2 = a.clone();
            a2.parts.clear();
            let mut b2 = b.clone();
            b2.parts.clear();
            (a2 != b2).then(|| b.clone())
        }
        _ => None,
    };
    let objects: Vec<(usize, Shared<Object>)> = new
        .objects
        .iter()
        .enumerate()
        .filter(|(i, o)| *i != obj.0 && old.objects.get(*i) != Some(*o))
        .map(|(i, o)| (i, o.clone()))
        .collect();
    let pages = (old.pages != new.pages).then(|| new.pages.clone());
    let libs = (old.libs != new.libs).then(|| new.libs.clone());
    let technologies = (old.technologies != new.technologies).then(|| new.technologies.clone());
    if own.is_none()
        && objects.is_empty()
        && pages.is_none()
        && libs.is_none()
        && technologies.is_none()
    {
        return None;
    }
    Some(OtherChanges {
        own,
        objects,
        pages,
        libs,
        technologies,
    })
}

impl Engine {
    /// The text cursor of label `i` (the edited label) for the preview.
    fn text_cursor(&mut self, i: usize, eval: &mut dyn ExprEval) -> Option<TextCursor> {
        let tp = self.textpos as i32;
        let es = self.edit_string()?;
        let slots = es.slots(eval);
        let hit = crate::text::slot_find(&slots, tp);
        let (part, in_param, offset) =
            match hit.and_then(|(k, lp)| slots.get(k).map(|s| (k, lp, s))) {
                Some((k, lp, (loc, _))) => match loc {
                    crate::text::PartLoc::Label(n) => (Some(*n), false, lp),
                    _ => {
                        // the ParamStart this value belongs to
                        let start = slots.iter().take(k).rev().find_map(|(l, _)| match l {
                            crate::text::PartLoc::Label(n) => Some(*n),
                            _ => None,
                        });
                        (start, true, lp)
                    }
                },
                None => (None, false, -1),
            };
        // the last script and line controls before the cursor
        let (mut script, mut line_style) = (0, 0);
        for (_, p) in slots.iter().take(hit.map_or(slots.len(), |(k, _)| k)) {
            match p {
                StringPart::NormalScript => script = 0,
                StringPart::Subscript => script = 1,
                StringPart::Superscript => script = 2,
                StringPart::NoLine => line_style = 0,
                StringPart::Underline => line_style = 1,
                StringPart::Overline => line_style = 2,
                _ => {}
            }
        }
        let line = self.text_cursor_line(tp, eval);
        let te = self.textend as i32;
        let end_line = if te > 0 && te < tp {
            self.text_cursor_line(te, eval)
        } else {
            None
        };
        Some(TextCursor {
            label: i,
            pos: self.textpos,
            script,
            line_style,
            part,
            in_param,
            offset,
            line,
            end_line,
        })
    }
}

/// The key state a button press with modifiers is looked up by (as `bindkey` names
/// it with [`keys::key_to_string`]: "Shift_Button3").
pub fn button_signature(button: u8, mods: Mods) -> i32 {
    button_state(button, mods)
}

/// The key state a key event ([`ToolEvent::Key`]) is looked up by.
pub fn key_signature(name: &str, mods: Mods) -> i32 {
    key_state(name, mods)
}

/// Key state of a mouse button with modifiers (`getkeysignature` for button events).
fn button_state(button: u8, mods: Mods) -> i32 {
    let b = match button {
        1..=5 => 256i32 << (button - 1),
        _ => return 0,
    };
    ((mods.state() & 0xf) | b) << 16
}

/// Key state of a key by keysym name with modifiers (`getkeysignature`): Shift counts
/// only for keys outside the 8-bit range or together with another modifier.
fn key_state(name: &str, mods: Mods) -> i32 {
    let ks = keys::string_to_key(name);
    if ks <= 0 {
        return ks;
    }
    let mut ks = ks | ((mods.state() & 0xe) << 16);
    if ks > 255 && mods.shift {
        ks |= SHIFT;
    }
    let _ = (CAPSLOCK, CTRL, ALT);
    ks
}

/// `compatible_function` for event mode `m` (an index of [`EVENT_MODES`]): whether key
/// binding function `function` can run in that mode. Two functions bound to the same key
/// conflict where both can run.
// Ported from xcircuit src/events.c (compatible_function)
pub fn compatible_in_mode(function: i32, m: usize) -> bool {
    let any = |v: &[usize]| v.contains(&m);
    let Some(name) = keys::func_to_string(function) else {
        return false;
    };
    match name {
        "Text Left" | "Text Right" | "Text Home" | "Text End" | "Text Return" | "Text Delete"
        | "Text Delete Param" => any(&[CATTEXT_MODE, TEXT_MODE, ETEXT_MODE]),
        "Linebreak" | "Halfspace" | "Quarterspace" | "Tab Stop" | "Tab Forward"
        | "Tab Backward" | "Superscript" | "Subscript" | "Normalscript" | "Underline"
        | "Overline" | "Nextfont" | "Boldfont" | "Italicfont" | "Normalfont" | "ISO Encoding"
        | "Special" | "Text Split" | "Text Up" | "Text Down" | "Parameter" => {
            any(&[TEXT_MODE, ETEXT_MODE])
        }
        "Anchor" => any(&[TEXT_MODE, ETEXT_MODE, MOVE_MODE, COPY_MODE, NORMAL_MODE]),
        "Delete Point" | "Insert Point" | "Append Point" | "Parameterize Point" => {
            any(&[EPOLY_MODE, EPATH_MODE])
        }
        "Next Point" => any(&[EPOLY_MODE, EPATH_MODE, EINST_MODE, EARC_MODE, ESPLINE_MODE]),
        "Attach" => any(&[
            EPOLY_MODE,
            EPATH_MODE,
            MOVE_MODE,
            COPY_MODE,
            WIRE_MODE,
            NORMAL_MODE,
        ]),
        "Rotate" | "Flip X" | "Flip Y" => any(&[MOVE_MODE, COPY_MODE, NORMAL_MODE, CATALOG_MODE]),
        "Snap" | "Swap" => any(&[MOVE_MODE, COPY_MODE, NORMAL_MODE]),
        "Double Snap" | "Halve Snap" | "Snap To" => {
            !any(&[CATALOG_MODE, CATTEXT_MODE, ASSOC_MODE, CATMOVE_MODE])
        }
        "Library Pop" => any(&[CATALOG_MODE, ASSOC_MODE]),
        "Library Edit"
        | "Library Delete"
        | "Library Duplicate"
        | "Library Hide"
        | "Library Virtual Copy"
        | "Library Move"
        | "Library Copy" => any(&[CATALOG_MODE]),
        "Library Directory" => any(&[CATALOG_MODE, NORMAL_MODE, ASSOC_MODE]),
        "Next Library" => any(&[CATALOG_MODE, NORMAL_MODE, ASSOC_MODE, CATMOVE_MODE]),
        "Select" | "Exit" => any(&[CATALOG_MODE, NORMAL_MODE]),
        "Pop" => any(&[MOVE_MODE, COPY_MODE, CATALOG_MODE, NORMAL_MODE, ASSOC_MODE]),
        "Push" => any(&[MOVE_MODE, COPY_MODE, CATALOG_MODE, NORMAL_MODE]),
        "Select Box" | "Wire" | "Delete" | "Rescale" | "Pin Label" | "Pin Global"
        | "Info Label" | "Connectivity" | "Box" | "Arc" | "Text" | "Exchange" | "Copy"
        | "Virtual Copy" | "Page Directory" | "Join" | "Unjoin" | "Spline" | "Edit" | "Undo"
        | "Redo" | "Select Save" | "Unselect" | "Dashed" | "Dotted" | "Solid" | "Dot" | "Write"
        | "Netlist" | "Sim" | "SPICE" | "SPICE Flat" | "PCB" | "Move" => m == NORMAL_MODE,
        "Nothing" | "View" | "Redraw" | "Zoom In" | "Zoom Out" | "Pan" | "Page" | "Help"
        | "Cancel" | "Prompt" => true,
        "Continue Copy" | "Finish Copy" => m == COPY_MODE,
        "Continue Element" | "Finish Element" => any(&[
            WIRE_MODE,
            BOX_MODE,
            ARC_MODE,
            SPLINE_MODE,
            EPATH_MODE,
            EPOLY_MODE,
            EARC_MODE,
            ESPLINE_MODE,
            MOVE_MODE,
            CATMOVE_MODE,
            EINST_MODE,
            RESCALE_MODE,
        ]),
        "Cancel Last" => any(&[
            WIRE_MODE,
            ARC_MODE,
            SPLINE_MODE,
            EPATH_MODE,
            EPOLY_MODE,
            EARC_MODE,
            EINST_MODE,
            ESPLINE_MODE,
        ]),
        "Finish" => any(&[
            FONTCAT_MODE,
            EFONTCAT_MODE,
            ASSOC_MODE,
            CATALOG_MODE,
            CATTEXT_MODE,
            MOVE_MODE,
            RESCALE_MODE,
            SELAREA_MODE,
            PAN_MODE,
            NORMAL_MODE,
            CATMOVE_MODE,
        ]),
        _ => false,
    }
}
