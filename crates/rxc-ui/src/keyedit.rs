// SPDX-License-Identifier: MIT
//! The Key Bindings window: every key-binding function with its keys, which the user
//! can remove, add (by pressing the key or clicking the mouse button in the window) and
//! reset to XCircuit's defaults.
//!
//! Every change is a Tcl `xcircuit::bindkey` command (`bindkey <key> <function>
//! [<value>]` to add, `bindkey <key> <function> forget` to remove), as a script would
//! run it, and is then written to the user's key-binding file ([`crate::keyfile`]),
//! which is loaded at startup. A key may run several functions (XCircuit's
//! `compatible_function` picks the one that can run in the event mode); the window
//! warns when a new key already runs another function in a mode the new one runs in.

use crate::core::Core;
use crate::keyfile::{self, Affected, Op};
use crate::keys;
use eframe::egui;
use rxc_engine::keys::{
    binding_diff, func_to_string, key_to_string, string_to_func, string_to_key, BindingKey,
    KeyBindings, FUNCTION_NAMES,
};
use rxc_engine::tools::{button_signature, compatible_in_mode, key_signature, Mods, PRESSTIME_MS};
use rxc_engine::EVENT_MODES;
use std::time::{Duration, Instant};

/// `Hold_` in a key state.
const HOLD: i32 = 64 << 16;

/// Waiting for the key of a new binding.
#[derive(Clone, Debug)]
pub struct Capture {
    pub function: String,
    /// A text key was pressed: its character comes with the text event (the X name
    /// of the key if it does not).
    wait_text: Option<String>,
    /// A button pressed in the capture box: button, modifiers, when.
    down: Option<(u8, Mods, Instant)>,
}

/// A captured key waiting for the user's decision (a conflict, or a value to give).
#[derive(Clone, Debug)]
pub struct Pending {
    pub function: String,
    pub key: i32,
    /// The value (empty: none), for functions that take one.
    pub value: String,
    pub takes_value: bool,
    /// Functions the key runs in a mode the new function runs in too.
    pub conflicts: Vec<String>,
    /// Functions the key runs in other modes only.
    pub others: Vec<String>,
}

/// The Key Bindings window's state.
#[derive(Clone, Debug, Default)]
pub struct KeysDlg {
    pub filter: String,
    pub changed_only: bool,
    pub capture: Option<Capture>,
    pub pending: Option<Pending>,
    /// The result of the last action.
    pub message: String,
    /// Where the capture box was drawn last frame (mouse buttons are captured there).
    pub pad: Option<egui::Rect>,
}

impl KeysDlg {
    /// Start waiting for the key of a new binding of `function`.
    pub fn start_capture(&mut self, function: &str) {
        self.pending = None;
        self.capture = Some(Capture {
            function: function.to_string(),
            wait_text: None,
            down: None,
        });
        self.message = String::new();
    }
}

/// One binding change, as a `bindkey` command.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyOp {
    pub key: i32,
    pub function: i32,
    pub op: Op,
}

impl KeyOp {
    /// The `xcircuit::bindkey` words.
    pub fn words(&self) -> Option<Vec<String>> {
        let f = func_to_string(self.function)?;
        let mut w = vec![
            "xcircuit::bindkey".to_string(),
            key_to_string(self.key),
            f.to_string(),
        ];
        match self.op {
            Op::Add(-1) => {}
            Op::Add(v) => w.push(v.to_string()),
            Op::Forget => w.push("forget".into()),
        }
        Some(w)
    }
}

/// Whether two functions can both run in some event mode (then one key bound to both
/// runs only one of them there).
pub fn overlap(a: i32, b: i32) -> bool {
    (0..EVENT_MODES.len()).any(|m| compatible_in_mode(a, m) && compatible_in_mode(b, m))
}

/// The other functions `key` runs: those that can run in a mode `function` runs in
/// (conflicts), and the others.
pub fn key_conflicts(k: &KeyBindings, key: i32, function: i32) -> (Vec<String>, Vec<String>) {
    let mut conflicts = Vec::new();
    let mut others = Vec::new();
    for b in k.list.iter().rev() {
        if b.window.is_some() || b.keywstate != key || b.function == function {
            continue;
        }
        let Some(n) = func_to_string(b.function) else {
            continue;
        };
        let v = if overlap(function, b.function) {
            &mut conflicts
        } else {
            &mut others
        };
        if !v.iter().any(|x| x == n) {
            v.push(n.to_string());
        }
    }
    (conflicts, others)
}

/// A binding as the window shows it: the `bindkey` key name, and the value if any.
pub fn chip_text(key: i32, value: i16) -> String {
    let k = crate::menus::symbol_key(&key_to_string(key));
    if value == -1 {
        k
    } else {
        format!("{k} ({value})")
    }
}

impl Core {
    /// Whether the Key Bindings window is waiting for a key: the canvas and the menus
    /// must not act on keys then.
    pub fn capturing_key(&self) -> bool {
        self.dialogs
            .iter()
            .any(|d| matches!(d, crate::dialogs::Dialog::Keys(k) if k.capture.is_some()))
    }

    /// XCircuit's default bindings as the session started (with the mouse-button set
    /// chosen last): the bindings the user's changes are compared with.
    pub fn default_bindings(&self) -> KeyBindings {
        // with the startup file's bindings, and the mouse-button set chosen since
        if let Some(base) = &self.rc_bindings {
            let mut base = base.clone();
            let two = self.current_two_button();
            if base.two_button != two {
                base.set_mouse_buttons(two);
            }
            return base;
        }
        match self.script.engine.try_borrow() {
            Ok(e) => e.default_key_bindings(),
            Err(_) => KeyBindings::defaults(),
        }
    }

    /// The bindings in effect.
    pub fn current_bindings(&self) -> KeyBindings {
        KeyBindings {
            list: self.bindings(),
            two_button: self.current_two_button(),
        }
    }

    fn current_two_button(&self) -> bool {
        self.script
            .engine
            .try_borrow()
            .map(|e| e.keys.two_button)
            .unwrap_or(false)
    }

    /// Go back to the bindings the key-binding file is applied to.
    fn reset_to_default_bindings(&mut self) {
        let base = self.rc_bindings.as_ref().map(|_| self.default_bindings());
        let Ok(mut e) = self.script.engine.try_borrow_mut() else {
            return;
        };
        e.reset_key_bindings();
        if let Some(base) = base {
            e.keys.list.retain(|b| b.window.is_some());
            e.keys.list.extend(base.list);
        }
    }

    /// Go back to the defaults, then run the key-binding file (each command on its
    /// own: an error is reported with its line and the rest still runs).
    pub fn load_keyfile(&mut self) {
        self.keyfile_errors.clear();
        self.reset_to_default_bindings();
        let Some(path) = self.keyfile.clone() else {
            return;
        };
        let mut errors = Vec::new();
        match keyfile::read(&path) {
            Ok(None) => self.keyfile_seen = None,
            Err(m) => errors.push(m),
            Ok(Some(text)) => {
                for (line, cmd) in keyfile::commands(&text) {
                    if let Err(e) = self.script.interp.eval_global(&cmd) {
                        errors.push(format!("line {line}: {}", e.message().trim_end()));
                    }
                }
                self.keyfile_seen = Some(text);
            }
        }
        let _ = self.after_keys();
        if let Some(first) = errors.first() {
            self.status = format!(
                "{}: {} error{} ({first}); see Options > Key Bindings",
                path.display(),
                errors.len(),
                if errors.len() == 1 { "" } else { "s" }
            );
        }
        self.keyfile_errors = errors;
    }

    /// Load the key-binding file again if it changed since it was read or written.
    pub fn reload_keyfile_if_changed(&mut self) {
        let Some(path) = self.keyfile.clone() else {
            return;
        };
        if let Ok(now) = keyfile::read(&path) {
            if now != self.keyfile_seen {
                self.load_keyfile();
            }
        }
    }

    fn after_keys(&mut self) -> Result<String, String> {
        self.eval("")
    }

    /// Write the bindings in effect to the key-binding file (only what differs from
    /// the defaults; the user's own lines stay, see [`keyfile::rewrite`]).
    pub fn save_keyfile(&mut self, aff: &Affected) -> Result<(), String> {
        let Some(path) = self.keyfile.clone() else {
            return Ok(());
        };
        let old = keyfile::read(&path)?;
        let base = self.default_bindings();
        let cur = self.current_bindings();
        if old.is_none() && binding_diff(&base, &cur) == (vec![], vec![]) {
            return Ok(());
        }
        let text = keyfile::rewrite(old.as_deref(), &base, &cur, aff);
        if old.as_deref() != Some(text.as_str()) {
            keyfile::write_atomic(&path, &text)?;
        }
        self.keyfile_seen = Some(text);
        Ok(())
    }

    /// Run binding changes as `xcircuit::bindkey` commands, then save them. Stops at
    /// the first command that fails (the ones before it stay, and are saved).
    pub fn apply_key_ops(&mut self, ops: &[KeyOp]) -> Result<(), String> {
        let mut r = Ok(());
        let mut done = Vec::new();
        for op in ops {
            let Some(w) = op.words() else {
                continue;
            };
            let words: Vec<&str> = w.iter().map(String::as_str).collect();
            if let Err(e) = self.call(&words) {
                r = Err(format!("{}: {}", rxc_tcl::format_list(&w), e.trim_end()));
                break;
            }
            done.push((op.key, op.function));
        }
        if !done.is_empty() {
            self.save_keyfile(&Affected::Pairs(done))?;
        }
        r
    }

    /// The changes that bring `function`'s bindings back to the defaults.
    pub fn reset_ops(&self, function: i32) -> Vec<KeyOp> {
        let (added, removed) = binding_diff(&self.default_bindings(), &self.current_bindings());
        let mut ops: Vec<KeyOp> = added
            .iter()
            .filter(|b| b.1 == function)
            .map(|&(key, function, _)| KeyOp {
                key,
                function,
                op: Op::Forget,
            })
            .collect();
        ops.extend(
            removed
                .iter()
                .rev()
                .filter(|b| b.1 == function)
                .map(|&(key, function, v)| KeyOp {
                    key,
                    function,
                    op: Op::Add(v),
                }),
        );
        ops
    }

    /// Back to XCircuit's defaults for every function (in their original order), and
    /// the file without any binding changes (its comments and other lines stay).
    pub fn reset_all_keys(&mut self) -> Result<(), String> {
        self.reset_to_default_bindings();
        let _ = self.after_keys();
        self.save_keyfile(&Affected::All)
    }
}

/// What a key event in the window gives while capturing: the key state, if complete.
fn captured(cap: &mut Capture, events: &[egui::Event], pad: Option<egui::Rect>) -> Option<i32> {
    for ev in events {
        match ev {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let chord = modifiers.ctrl || modifiers.alt || modifiers.mac_cmd;
                let Some(name) = keys::key_name(*key) else {
                    continue;
                };
                if keys::produces_text(*key) && !chord {
                    // the character (shifted or not) comes with the text event, as the
                    // canvas takes it
                    let n = if modifiers.shift {
                        name.to_uppercase()
                    } else {
                        name
                    };
                    cap.wait_text = Some(n);
                    continue;
                }
                return Some(key_signature(&name, keys::mods(modifiers)));
            }
            egui::Event::Text(t) => {
                if let Some(n) = t.chars().next().and_then(keys::char_name) {
                    cap.wait_text = None;
                    return Some(key_signature(&n, Mods::default()));
                }
            }
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            } => {
                let Some(b) = keys::button(*button) else {
                    continue;
                };
                if *pressed {
                    if pad.is_some_and(|r| r.contains(*pos)) {
                        cap.down = Some((b, keys::mods(modifiers), Instant::now()));
                    }
                } else if let Some((b0, m, t)) = cap.down.take() {
                    let mut ks = button_signature(b0, m);
                    if t.elapsed() >= Duration::from_millis(PRESSTIME_MS as u64) {
                        ks |= HOLD;
                    }
                    return Some(ks);
                }
            }
            _ => {}
        }
    }
    // a text key without its text event (an unusual layout): its X name
    cap.wait_text
        .take()
        .map(|n| key_signature(&n, Mods::default()))
}

/// A captured key for `function`: bind it now, or ask first (conflicts, a value).
pub fn on_captured(core: &mut Core, d: &mut KeysDlg, function: &str, key: i32) {
    let name = key_to_string(key);
    if key <= 0 || string_to_key(&name) != key {
        d.message = format!("{name}: XCircuit has no name for this key; try another");
        return;
    }
    let f = string_to_func(function, None);
    let cur = core.current_bindings();
    if cur
        .list
        .iter()
        .any(|b| b.window.is_none() && b.keywstate == key && b.function == f)
    {
        d.message = format!("{name} already runs {function}");
        return;
    }
    let (conflicts, others) = key_conflicts(&cur, key, f);
    let takes_value = core
        .default_bindings()
        .list
        .iter()
        .any(|b| b.function == f && b.value != -1);
    if conflicts.is_empty() && !takes_value {
        let r = core.apply_key_ops(&[KeyOp {
            key,
            function: f,
            op: Op::Add(-1),
        }]);
        d.message = match r {
            Ok(()) if others.is_empty() => format!("{name} now runs {function}"),
            Ok(()) => format!(
                "{name} now runs {function} (and {} in other modes)",
                others.join(", ")
            ),
            Err(e) => e,
        };
        return;
    }
    d.pending = Some(Pending {
        function: function.to_string(),
        key,
        value: String::new(),
        takes_value,
        conflicts,
        others,
    });
}

/// Draw the Key Bindings window.
pub fn keys_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut KeysDlg) {
    // capture first, before any widget sees the key
    if let Some(cap) = d.capture.as_mut() {
        let events = ui.input(|i| i.events.clone());
        let got = captured(cap, &events, d.pad);
        ui.input_mut(|i| {
            i.events
                .retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)))
        });
        if let Some(id) = ui.memory(|m| m.focused()) {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        if let Some(key) = got {
            let f = cap.function.clone();
            d.capture = None;
            on_captured(core, d, &f, key);
        } else {
            ui.ctx().request_repaint();
        }
    }
    file_bar(ui, core, d);
    ui.separator();
    if let Some(cap) = &d.capture {
        let mut cancel = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.strong(format!("New key for {}", cap.function));
            ui.label(
                "Press the key (with Control, Shift or Alt if you like), or click a mouse \
                 button in the box below (hold it longer than 0.2 s for Hold_).",
            );
            let (r, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width().min(420.0), 44.0),
                egui::Sense::hover(),
            );
            ui.painter()
                .rect_filled(r, 4.0, ui.visuals().extreme_bg_color);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "click a mouse button here",
                egui::FontId::proportional(13.0),
                ui.visuals().weak_text_color(),
            );
            d.pad = Some(r);
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if cancel {
            d.capture = None;
            d.pad = None;
        }
    } else {
        d.pad = None;
    }
    pending_ui(ui, core, d);
    if !d.message.is_empty() {
        ui.label(&d.message);
    }
    let base = core.default_bindings();
    let cur = core.current_bindings();
    let (added, removed) = binding_diff(&base, &cur);
    ui.horizontal(|ui| {
        ui.label("Find:");
        let busy = d.capture.is_some();
        ui.add_enabled(
            !busy,
            egui::TextEdit::singleline(&mut d.filter)
                .hint_text("function or key")
                .desired_width(180.0),
        );
        ui.checkbox(&mut d.changed_only, "Changed only");
        let n = added.len() + removed.len();
        if ui
            .add_enabled(n > 0, egui::Button::new("Reset all to defaults"))
            .on_hover_text("XCircuit's default bindings for every function")
            .clicked()
        {
            d.capture = None;
            d.pending = None;
            d.message = match core.reset_all_keys() {
                Ok(()) => "all key bindings are XCircuit's defaults".into(),
                Err(e) => e,
            };
        }
        if n > 0 {
            ui.weak(format!(
                "{n} change{} from the defaults",
                if n == 1 { "" } else { "s" }
            ));
        }
    });
    ui.separator();
    let filter = d.filter.trim().to_lowercase();
    let mut ops: Option<(Vec<KeyOp>, String)> = None;
    let mut capture: Option<String> = None;
    let list_h = (ui.available_height() - 8.0).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt("rxc-keys-list")
        .max_height(list_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // columns: function, keys (wrapping), buttons
            let name_w = 170.0;
            let buttons_w = 130.0;
            let keys_w = (ui.available_width() - name_w - buttons_w - 24.0).max(120.0);
            for (fi, name) in FUNCTION_NAMES.iter().enumerate() {
                let f = fi as i32;
                let keys: Vec<BindingKey> = cur
                    .list
                    .iter()
                    .rev()
                    .filter(|b| b.window.is_none() && b.function == f)
                    .map(|b| (b.keywstate, b.function, b.value))
                    .collect();
                let gone: Vec<BindingKey> = removed.iter().filter(|b| b.1 == f).copied().collect();
                let changed = !gone.is_empty() || added.iter().any(|b| b.1 == f);
                if d.changed_only && !changed {
                    continue;
                }
                if !filter.is_empty()
                    && !name.to_lowercase().contains(&filter)
                    && !keys.iter().any(|b| {
                        let name = key_to_string(b.0);
                        crate::menus::symbol_key(&name).to_lowercase() == filter
                            || name.to_lowercase() == filter
                    })
                {
                    continue;
                }
                let label = if changed {
                    egui::RichText::new(format!("{name} *")).strong()
                } else {
                    egui::RichText::new(*name)
                };
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(name_w, 18.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_width(name_w);
                            ui.add(egui::Label::new(label).truncate())
                        },
                    )
                    .inner
                    .on_hover_text(if changed {
                        "* differs from XCircuit's defaults"
                    } else {
                        "as in XCircuit's defaults"
                    });
                    ui.allocate_ui_with_layout(
                        egui::vec2(keys_w, 18.0),
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            ui.set_width(keys_w);
                            let mut base_left: Vec<BindingKey> = base
                                .list
                                .iter()
                                .filter(|b| b.window.is_none() && b.function == f)
                                .map(|b| (b.keywstate, b.function, b.value))
                                .collect();
                            for b in &keys {
                                let is_default = match base_left.iter().position(|x| x == b) {
                                    Some(p) => {
                                        base_left.remove(p);
                                        true
                                    }
                                    None => false,
                                };
                                let mut t =
                                    egui::RichText::new(format!("{} ×", chip_text(b.0, b.2)))
                                        .monospace();
                                if !is_default {
                                    t = t.color(ui.visuals().warn_fg_color);
                                }
                                let tip = if is_default {
                                    "a default binding; click to remove it"
                                } else {
                                    "your binding (not a default); click to remove it"
                                };
                                if ui.small_button(t).on_hover_text(tip).clicked() {
                                    ops = Some((
                                        vec![KeyOp {
                                            key: b.0,
                                            function: f,
                                            op: Op::Forget,
                                        }],
                                        format!("{} no longer runs {name}", key_to_string(b.0)),
                                    ));
                                }
                            }
                            for b in &gone {
                                let t = egui::RichText::new(chip_text(b.0, b.2))
                                    .monospace()
                                    .strikethrough()
                                    .weak();
                                if ui
                                    .small_button(t)
                                    .on_hover_text(
                                        "a default binding you removed; click to restore it",
                                    )
                                    .clicked()
                                {
                                    ops = Some((
                                        vec![KeyOp {
                                            key: b.0,
                                            function: f,
                                            op: Op::Add(b.2),
                                        }],
                                        format!("{} runs {name} again", key_to_string(b.0)),
                                    ));
                                }
                            }
                            if keys.is_empty() && gone.is_empty() {
                                ui.weak("unbound");
                            }
                        },
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("Add key…")
                            .on_hover_text("then press the key or click the mouse button")
                            .clicked()
                        {
                            capture = Some(name.to_string());
                        }
                        if ui
                            .add_enabled(changed, egui::Button::new("Reset").small())
                            .on_hover_text("XCircuit's default keys for this function")
                            .clicked()
                        {
                            ops = Some((
                                core.reset_ops(f),
                                format!("{name}: back to the default keys"),
                            ));
                        }
                    });
                });
                ui.separator();
            }
        });
    if let Some(f) = capture {
        d.start_capture(&f);
    }
    if let Some((ops, ok)) = ops {
        d.message = match core.apply_key_ops(&ops) {
            Ok(()) => ok,
            Err(e) => e,
        };
    }
}

/// The file's path and its buttons, and the errors of its last load.
fn file_bar(ui: &mut egui::Ui, core: &mut Core, d: &mut KeysDlg) {
    let Some(path) = core.keyfile.clone() else {
        ui.weak("Changes last for this session only (no configuration directory).");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label("Saved in");
        ui.monospace(path.display().to_string());
    });
    ui.weak(
        "Your changes are kept there as XCircuit bindkey commands (the same lines work in \
         .xcircuitrc). Edit it by hand if you like (Open file, or Open folder to find it), \
         then Reload from file.",
    );
    ui.horizontal(|ui| {
        if ui.button("Open file").clicked() {
            d.message = open_file(core, &path);
        }
        if ui.button("Open folder").clicked() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
                d.message = match keyfile::open_with_system(dir) {
                    Ok(()) => format!("opened {}", dir.display()),
                    Err(e) => e,
                };
            }
        }
        if ui
            .button("Reload from file")
            .on_hover_text("XCircuit's defaults, then the file: hand edits take effect")
            .clicked()
        {
            d.capture = None;
            d.pending = None;
            core.load_keyfile();
            d.message = if core.keyfile_errors.is_empty() {
                "reloaded".into()
            } else {
                "reloaded, with errors (the rest of the file applies)".into()
            };
        }
    });
    if !core.keyfile_errors.is_empty() {
        let red = ui.visuals().error_fg_color;
        for e in core.keyfile_errors.iter().take(20) {
            ui.colored_label(red, e);
        }
    }
}

/// Open the file in the system's editor, creating it (with its header) first.
fn open_file(core: &mut Core, path: &std::path::Path) -> String {
    if !path.exists() {
        if let Err(e) = keyfile::write_atomic(path, &keyfile::header()) {
            return e;
        }
        core.keyfile_seen = keyfile::read(path).ok().flatten();
    }
    match keyfile::open_with_system(path) {
        Ok(()) => format!(
            "opened {}; press Reload from file after editing",
            path.display()
        ),
        Err(e) => e,
    }
}

/// The question about a captured key.
fn pending_ui(ui: &mut egui::Ui, core: &mut Core, d: &mut KeysDlg) {
    let Some(p) = d.pending.clone() else {
        return;
    };
    let name = key_to_string(p.key);
    let f = string_to_func(&p.function, None);
    let mut close = false;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.strong(format!("{name} for {}", p.function));
        if !p.conflicts.is_empty() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "{name} already runs {} in a mode where {} runs too.",
                    p.conflicts.join(", "),
                    p.function
                ),
            );
            ui.weak(
                "Replace takes the key from them. Keep both binds it to all of them: in \
                 the modes where several can run, the binding made first runs.",
            );
        }
        if !p.others.is_empty() {
            ui.weak(format!(
                "{name} also runs {} (in other modes).",
                p.others.join(", ")
            ));
        }
        let mut value_ok = true;
        let mut value: i16 = -1;
        if p.takes_value {
            ui.horizontal(|ui| {
                ui.label("Value:");
                if let Some(pp) = d.pending.as_mut() {
                    ui.add(
                        egui::TextEdit::singleline(&mut pp.value)
                            .hint_text("none")
                            .desired_width(60.0),
                    );
                    let t = pp.value.trim();
                    if !t.is_empty() {
                        match t.parse::<i16>() {
                            Ok(v) if v != -1 => value = v,
                            _ => value_ok = false,
                        }
                    }
                }
                ui.weak(format!(
                    "(the defaults give {} one, e.g. r Rotate 15)",
                    p.function
                ));
            });
        }
        let add = KeyOp {
            key: p.key,
            function: f,
            op: Op::Add(value),
        };
        ui.horizontal(|ui| {
            let mut run: Option<Vec<KeyOp>> = None;
            if p.conflicts.is_empty() {
                if ui
                    .add_enabled(value_ok, egui::Button::new("Bind"))
                    .clicked()
                {
                    run = Some(vec![add.clone()]);
                }
            } else {
                if ui
                    .add_enabled(value_ok, egui::Button::new("Replace"))
                    .on_hover_text(format!("{name} no longer runs {}", p.conflicts.join(", ")))
                    .clicked()
                {
                    let mut v: Vec<KeyOp> = p
                        .conflicts
                        .iter()
                        .map(|c| KeyOp {
                            key: p.key,
                            function: string_to_func(c, None),
                            op: Op::Forget,
                        })
                        .collect();
                    v.push(add.clone());
                    run = Some(v);
                }
                if ui
                    .add_enabled(value_ok, egui::Button::new("Keep both"))
                    .clicked()
                {
                    run = Some(vec![add.clone()]);
                }
            }
            if ui.button("Cancel").clicked() {
                close = true;
                d.message = String::new();
            }
            if let Some(ops) = run {
                close = true;
                d.message = match core.apply_key_ops(&ops) {
                    Ok(()) => format!("{name} now runs {}", p.function),
                    Err(e) => e,
                };
            }
        });
    });
    if close {
        d.pending = None;
    }
}
