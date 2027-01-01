// SPDX-License-Identifier: MIT
//! The main window in XCircuit's layout: menu bar on top, toolbar on the right, the
//! drawing area with its scrollbars (vertical on the left, horizontal at the bottom),
//! and the info bar (grid and snap, coordinates, mode, messages) at the bottom.

use crate::console;
use crate::core::Core;
use crate::dialogs;
use crate::keys;
use crate::menus::{self, Action, MenuEntry, Node, TOOLBAR};
use crate::view::{thumb, URect};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rxc_engine::tools::{CursorShape, ToolEvent, ToolResult};
use rxc_render::MAX_DIM;
use std::sync::{Arc, Mutex};

/// Width of the scrollbars.
const SCROLL: f32 = 14.0;
/// Toolbar icon size (the 20 px XCircuit images at 3/2, as `XCOps(iconzoom)` 3/2).
const ICON: f32 = 26.0;
/// Gap between toolbar buttons (points).
const TOOL_GAP: f32 = 1.0;
/// Frames to wait for a requested screenshot before giving up.
const SHOT_TIMEOUT_FRAMES: u64 = 600;

/// The size of the hand drawn as the pointer, in points.
const PALM_SIZE: f32 = 24.0;

/// A screenshot request: where to save, and the frame to take it at.
#[derive(Clone, Debug)]
pub struct Shot {
    pub path: std::path::PathBuf,
    pub frame: u64,
}

/// The eframe application.
pub struct App {
    pub core: Core,
    entries: Vec<MenuEntry>,
    tree: Vec<Node>,
    texture: Option<egui::TextureHandle>,
    /// What the texture shows: generation, pixel size.
    drawn: Option<(u64, [usize; 2])>,
    icons: Vec<Option<egui::TextureHandle>>,
    icons_loaded: bool,
    canvas_rect: Rect,
    /// A button is down in the canvas (events go to the engine until it is released).
    pressing: bool,
    /// Where the pointer was, while the right button drags the page (Pan tool).
    right_drag: Option<Pos2>,
    frame: u64,
    shot: Option<Shot>,
    shot_image: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    shot_requested: bool,
    /// Saved screenshot (or the error).
    pub shot_result: Arc<Mutex<Option<Result<(), String>>>>,
    tooltip: String,
    /// Shortcut text per menu entry: the engine's keys for the same function, then the
    /// entry's own accelerators; and the generation of the key bindings it was made for.
    shortcuts: Vec<String>,
    shortcuts_for: Option<u64>,
    /// Menu accelerators (the catalog's "Menu:" keys) and the entries they run.
    accels: Vec<(menus::Combo, usize)>,
    title: String,
    title_gen: u64,
    /// Overlay decorations for the drawn generation: highlighted net parts inside
    /// sub-objects, their pin marks, and the text cursor (canvas points).
    highlight_lines: Vec<crate::state::Polyline>,
    highlight_marks: Vec<(f32, f32)>,
    cursor_line: Option<[(f32, f32); 2]>,
    cursor_end: Option<[(f32, f32); 2]>,
    overlay_for: Option<(u64, [i64; 3])>,
    /// The Text menu's font groups the entries were made for (and their marks).
    fonts: menus::FontMenus,
    /// Increases when the entries or their shortcut texts change.
    menu_gen: u64,
    /// The macOS menu bar (when it is used, the egui menu bar is not drawn), and the
    /// menu generation it shows.
    #[cfg(target_os = "macos")]
    native: Option<(crate::native_menu::macos::NativeMenu, u64)>,
}

impl App {
    pub fn new(core: Core, shot: Option<Shot>) -> App {
        let entries = menus::entries();
        let tree = menus::tree(&entries);
        App {
            core,
            entries,
            tree,
            texture: None,
            drawn: None,
            icons: Vec::new(),
            icons_loaded: false,
            canvas_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            pressing: false,
            right_drag: None,
            frame: 0,
            shot,
            shot_image: Arc::new(Mutex::new(None)),
            shot_requested: false,
            shot_result: Arc::new(Mutex::new(None)),
            tooltip: String::new(),
            shortcuts: Vec::new(),
            shortcuts_for: None,
            accels: Vec::new(),
            title: String::new(),
            title_gen: 0,
            highlight_lines: Vec::new(),
            highlight_marks: Vec::new(),
            cursor_line: None,
            cursor_end: None,
            overlay_for: None,
            fonts: menus::FontMenus::default(),
            menu_gen: 0,
            #[cfg(target_os = "macos")]
            native: None,
        }
    }

    /// Rebuild the menu entries when the fonts' menu entries change (a font loaded).
    fn update_font_menus(&mut self) {
        let f = self.core.font_menus();
        if !f.same_entries(&self.fonts) || self.menu_gen == 0 {
            self.entries = menus::entries_with(&f);
            self.tree = menus::tree(&self.entries);
            self.shortcuts_for = None;
            self.menu_gen += 1;
        }
        self.fonts = f;
    }

    /// Run a menu entry, as a click on it does.
    pub fn run_entry(&mut self, path: &str) {
        let canonical = menus::canonical_path(path);
        let path = canonical.as_str();
        let Some(e) = self.entries.iter().find(|e| e.path == path).cloned() else {
            self.core.status = format!("no menu entry \"{path}\"");
            return;
        };
        let res = self.core.run_action(&e.action);
        self.report(res);
    }

    /// The menu entry paths, in menu order (with the font groups of the loaded fonts).
    pub fn entry_paths(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.path.clone()).collect()
    }

    /// The plan of the native menu bar for the current entries and key bindings.
    pub fn native_plan(&self) -> Vec<crate::native_menu::Plan> {
        crate::native_menu::plan(
            &self.tree,
            &self.entries,
            &self.shortcuts,
            &self.core.bindings(),
            &menus::is_check,
            &menus::engine_function,
        )
    }

    /// Whether the menus are in the macOS menu bar (the window draws none then).
    pub fn native_menu_active(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.native.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Put the menus into the macOS menu bar (main thread, `NSApplication` running: the
    /// eframe app creator). Elsewhere, or if it fails, the window keeps its menu bar.
    pub fn init_native_menu(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            self.update_font_menus();
            self.update_shortcuts();
            self.install_native_menu(ctx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = ctx;
    }

    #[cfg(target_os = "macos")]
    fn install_native_menu(&mut self, ctx: &egui::Context) {
        let plan = self.native_plan();
        let r = {
            let state = |p: &str| self.menu_check(p);
            crate::native_menu::macos::NativeMenu::install(&plan, &state, ctx)
        };
        match r {
            Ok(m) => {
                if debug() {
                    eprintln!(
                        "rxc-ui: native menu bar: {} items ({} with native accelerators), {} check items",
                        m.count,
                        m.accels,
                        m.checks.len()
                    );
                }
                self.native = Some((m, self.menu_gen));
            }
            Err(e) => {
                eprintln!("rxc-ui: no native menu bar ({e}); the window shows its menu bar");
                self.native = None;
            }
        }
    }

    /// The native menu bar each frame: run activated items, follow the check states,
    /// rebuild when the entries or the key bindings change.
    #[cfg(target_os = "macos")]
    fn native_frame(&mut self, ctx: &egui::Context) {
        let Some((m, built)) = &self.native else {
            return;
        };
        let paths = m.activated();
        let stale = *built != self.menu_gen;
        for p in paths {
            if debug() {
                eprintln!("rxc-ui: native menu: {p}");
            }
            egui::Popup::close_all(ctx);
            self.run_entry(&p);
            ctx.request_repaint();
        }
        if stale {
            self.install_native_menu(ctx);
        }
        let fonts = self.fonts.clone();
        let toolbar = (self.core.show_toolbar, self.core.toolbar_left);
        let engine = self.core.script.engine.clone();
        let marks = self.text_marks();
        if let Some((m, _)) = &mut self.native {
            let state = |p: &str| -> Option<bool> {
                if let Some(c) = fonts.check(p) {
                    return Some(c);
                }
                if let Some(on) = menus::text_mark(p, marks) {
                    return Some(on);
                }
                let e = engine.try_borrow().ok()?;
                menu_check_state(p, &e, toolbar)
            };
            m.sync_checks(&state);
            // single-key shortcuts must not take letters typed into a label or a field
            // nor the key the Key Bindings window captures (Cmd shortcuts are off then too)
            let capturing = self.core.capturing_key();
            let typing = matches!(self.core.mode, 8 | 11 | 16)
                || ctx.egui_wants_keyboard_input()
                || self.core.console.wants_keys
                || self.core.terminal.wants_keys
                || capturing;
            m.set_plain_keys(!typing);
            m.set_cmd_keys(!capturing);
        }
    }

    /// Rebuild the menu shortcut texts when the key bindings change.
    fn update_shortcuts(&mut self) {
        let n = self
            .core
            .script
            .engine
            .try_borrow()
            .map(|e| e.keys.signature() ^ (e.flags & rxc_engine::KEYOVERRIDE) as u64)
            .unwrap_or(0);
        if self.shortcuts_for == Some(n) && self.shortcuts.len() == self.entries.len() {
            return;
        }
        self.shortcuts_for = Some(n);
        self.menu_gen += 1;
        self.accels.clear();
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            let mut keys: Vec<String> = match menus::engine_function(&e.path) {
                Some(f) => self.core.function_keys(f),
                None => Vec::new(),
            };
            for k in &e.keys {
                if let Some(c) = menus::Combo::parse(k) {
                    self.accels.push((c, i));
                }
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
            keys.truncate(3);
            out.push(keys.join(", "));
        }
        self.shortcuts = out;
    }

    /// The menu entry of an accelerator key.
    pub fn accel_entry(&self, c: &menus::Combo) -> Option<String> {
        self.accels
            .iter()
            .find(|(k, _)| k == c)
            .and_then(|(_, i)| self.entries.get(*i))
            .map(|e| e.path.clone())
    }

    /// The toolbar's hand icon (the Pan tool's).
    fn palm(&self) -> Option<egui::TextureId> {
        let i = TOOLBAR.iter().position(|t| t.name == "pn")?;
        self.icons.get(i)?.as_ref().map(egui::TextureHandle::id)
    }

    fn load_icons(&mut self, ctx: &egui::Context) {
        if self.icons_loaded {
            return;
        }
        self.icons_loaded = true;
        let dirs = self
            .core
            .script
            .engine
            .try_borrow()
            .map(|e| e.env.lib_dirs.clone())
            .unwrap_or_default();
        for t in TOOLBAR.iter() {
            let mut tex = None;
            for d in &dirs {
                let p = d.join("pixmaps").join(format!("{}.png", t.name));
                let Ok(bytes) = std::fs::read(&p) else {
                    continue;
                };
                let Ok(img) = rxc_render::decode_png(&bytes) else {
                    continue;
                };
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.data,
                );
                tex = Some(ctx.load_texture(
                    format!("tool-{}", t.name),
                    ci,
                    egui::TextureOptions::LINEAR,
                ));
                break;
            }
            self.icons.push(tex);
        }
    }

    fn report(&mut self, r: Result<String, String>) {
        if let Err(e) = r {
            self.core.status = e;
        }
    }

    // ------------------------------------------------------------------ menus

    /// The window title (the current file and its changed flag).
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The menu path of node `n` in the menu at `parent`.
    fn node_path(&self, parent: &str, n: &Node) -> String {
        match n.entry.and_then(|i| self.entries.get(i)) {
            Some(e) => e.path.clone(),
            None => format!("{parent} > {}", n.label),
        }
    }

    fn menu_node(&mut self, ui: &mut egui::Ui, n: &Node, path: &str) {
        if let Some(i) = n.entry {
            let Some(e) = self.entries.get(i).cloned() else {
                return;
            };
            let mut label = n.label.clone();
            if matches!(e.action, Action::Unsupported(_)) {
                label.push_str(" (n/a)");
            }
            let check = self.menu_check(&e.path);
            let mut b = match check {
                Some(on) => egui::Button::new(label).selected(on),
                None => egui::Button::new(label),
            };
            if let Some(k) = self.shortcuts.get(i).filter(|k| !k.is_empty()) {
                b = b.shortcut_text(k.as_str());
            }
            let r = ui.add(b);
            let r = match &e.action {
                Action::Unsupported(why) => r.on_hover_text(*why),
                _ => r,
            };
            if r.clicked() {
                let res = self.core.run_action(&e.action);
                self.report(res);
                ui.close();
            }
        } else {
            ui.menu_button(n.label.as_str(), |ui| {
                let mut previous = String::new();
                for c in &n.children {
                    let path = self.node_path(path, c);
                    if menus::starts_group(&previous, &path) {
                        ui.separator();
                    }
                    self.menu_node(ui, c, &path);
                    previous = path;
                }
            });
        }
    }

    /// The script and line style at the text cursor (normal when not typing).
    fn text_marks(&self) -> (u8, u8) {
        self.core
            .preview
            .text_cursor
            .map_or((0, 0), |t| (t.script, t.line_style))
    }

    /// The on/off state of a check-button menu entry.
    pub fn menu_check(&self, path: &str) -> Option<bool> {
        if let Some(c) = self.fonts.check(path) {
            return Some(c);
        }
        if let Some(on) = menus::text_mark(path, self.text_marks()) {
            return Some(on);
        }
        let e = self.core.script.engine.try_borrow().ok()?;
        menu_check_state(path, &e, (self.core.show_toolbar, self.core.toolbar_left))
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            let tree = self.tree.clone();
            for n in &tree {
                self.menu_node(ui, n, &n.label);
            }
        });
    }

    // ------------------------------------------------------------------ toolbar

    /// The toolbar's popup menus (`elementsmenu`'s border, fill, color and parameter
    /// menus), marked with the state of the selection or the defaults
    /// (`setoptionmenu`).
    fn popup(&mut self, ui: &mut egui::Ui, name: &str) {
        let run = |s: &str, ui: &mut egui::Ui, core: &mut Core| {
            if let Err(e) = core.eval(s) {
                core.status = e;
            }
            ui.close();
        };
        let st = self.core.style_state();
        let radio = |ui: &mut egui::Ui, on: bool, l: &str| ui.add(egui::RadioButton::new(on, l));
        let check = |ui: &mut egui::Ui, on: bool, l: &str| {
            let mut b = on;
            ui.add(egui::Checkbox::new(&mut b, l)).clicked()
        };
        match name {
            "co" => {
                let colors: Vec<[u8; 3]> = self
                    .core
                    .script
                    .engine
                    .try_borrow()
                    .map(|e| {
                        e.doc
                            .colors
                            .iter()
                            .map(|c| {
                                [
                                    (c.red >> 8) as u8,
                                    (c.green >> 8) as u8,
                                    (c.blue >> 8) as u8,
                                ]
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if ui.button("Add New Color").clicked() {
                    run("xcircuit::picknewcolor", ui, &mut self.core);
                }
                ui.separator();
                if radio(ui, st.color == rxc_model::DEFAULTCOLOR, "Inherit Color").clicked() {
                    run("color set inherit", ui, &mut self.core);
                }
                for (i, c) in colors.iter().enumerate() {
                    let on = st.color == i as i32;
                    let r = ui.horizontal(|ui| {
                        let r = ui.add(egui::RadioButton::new(on, ""));
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(40.0, 14.0), Sense::hover());
                        ui.painter()
                            .rect_filled(rect, 2.0, Color32::from_rgb(c[0], c[1], c[2]));
                        ui.label(format!("{i}"));
                        r
                    });
                    if r.inner.clicked() || r.response.clicked() {
                        run(&format!("color set {i}"), ui, &mut self.core);
                    }
                }
            }
            "bd" => {
                if ui.button("Linewidth...").clicked() {
                    run("xcircuit::promptborderwidth", ui, &mut self.core);
                }
                ui.separator();
                let ls = st.line_style();
                for (l, v) in [
                    ("Solid", "solid"),
                    ("Dashed", "dashed"),
                    ("Dotted", "dotted"),
                    ("Unbordered", "unbordered"),
                ] {
                    if radio(ui, ls == v, l).clicked() {
                        run(&format!("xcircuit::border {v}"), ui, &mut self.core);
                    }
                }
                ui.separator();
                let style = st.style;
                use rxc_model::{BBOX, CLIPMASK, SQUARECAP, UNCLOSED};
                let closed = style & UNCLOSED == 0;
                if check(ui, closed, "Closed") {
                    let v = if closed { "unclosed" } else { "closed" };
                    run(&format!("xcircuit::border {v}"), ui, &mut self.core);
                }
                let sq = style & SQUARECAP != 0;
                if check(ui, sq, "Square Endcaps") {
                    let v = if sq { "round" } else { "square" };
                    run(&format!("xcircuit::border {v}"), ui, &mut self.core);
                }
                let bb = style & BBOX != 0;
                if check(ui, bb, "Bounding Box") {
                    run(
                        &format!("xcircuit::border bbox {}", !bb),
                        ui,
                        &mut self.core,
                    );
                }
                let cm = style & CLIPMASK != 0;
                if check(ui, cm, "Clipmask") {
                    run(
                        &format!("xcircuit::border clipmask {}", !cm),
                        ui,
                        &mut self.core,
                    );
                }
                let manh = self
                    .core
                    .script
                    .eval("xcircuit::config manhattan")
                    .map(|v| v == "true" || v == "1")
                    .unwrap_or(false);
                if check(ui, manh, "Manhattan Draw") {
                    run(
                        &format!("xcircuit::config manhattan {}", !manh),
                        ui,
                        &mut self.core,
                    );
                }
                let medit = self
                    .core
                    .script
                    .eval("xcircuit::config boxedit")
                    .map(|v| v == "manhattan")
                    .unwrap_or(false);
                if check(ui, medit, "Manhattan Edit") {
                    let v = if medit { "normal" } else { "manhattan" };
                    run(&format!("xcircuit::config boxedit {v}"), ui, &mut self.core);
                }
            }
            "fi" => {
                let f = st.fill_amount() as i32;
                for v in [100, 88, 75, 62, 50, 38, 25, 12] {
                    // 12.5 % steps: the menu's 88 and 38 are the style's 87 and 37
                    let on = st.style & rxc_model::FILLED != 0 && (f - v).abs() <= 1;
                    if radio(ui, on, &format!("{v}%")).clicked() {
                        run(&format!("xcircuit::fill {v} opaque"), ui, &mut self.core);
                    }
                }
                let unfilled = st.style & rxc_model::FILLED == 0;
                if radio(ui, unfilled, "White / no fill").clicked() {
                    run("xcircuit::fill 0 transparent", ui, &mut self.core);
                }
                ui.separator();
                let opaque = st.style & rxc_model::OPAQUE != 0;
                if radio(ui, opaque, "Opaque").clicked() {
                    run("xcircuit::fill opaque", ui, &mut self.core);
                }
                if radio(ui, !opaque, "Transparent").clicked() {
                    run("xcircuit::fill transparent", ui, &mut self.core);
                }
            }
            _ => {
                if ui.button("Manage Parameters...").clicked() {
                    run("xcircuit::prompteditparams", ui, &mut self.core);
                }
                ui.separator();
                use rxc_model::*;
                for (l, t) in [
                    ("X Position", P_POSITION_X),
                    ("Y Position", P_POSITION_Y),
                    ("Anchoring", P_ANCHOR),
                    ("Rotation", P_ROTATION),
                    ("Style", P_STYLE),
                    ("Scale", P_SCALE),
                    ("Linewidth", P_LINEWIDTH),
                    ("Color", P_COLOR),
                    ("Start Angle", P_ANGLE1),
                    ("End Angle", P_ANGLE2),
                    ("Radius", P_RADIUS),
                    ("Minor Axis", P_MINOR_AXIS),
                ] {
                    // only the properties the selected element has (`setparammarks`)
                    let applies = st.elemtype == 0
                        || crate::state::PARAM_SELECT
                            .get(t as usize)
                            .is_some_and(|m| m & st.elemtype != 0);
                    if !applies {
                        continue;
                    }
                    let on = st.params.contains(&t);
                    let tname = crate::state::PARAM_TYPES
                        .get(t as usize)
                        .copied()
                        .unwrap_or("");
                    if check(ui, on, l) {
                        let op = if on { "replace" } else { "make" };
                        run(
                            &format!("xcircuit::parameter {op} {{{tname}}}"),
                            ui,
                            &mut self.core,
                        );
                    }
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // packed like XCircuit's Tk toolbar: 1 px between buttons, 1 px button padding
        ui.spacing_mut().item_spacing = Vec2::splat(TOOL_GAP);
        ui.spacing_mut().button_padding = Vec2::splat(1.0);
        let rows = ((ui.available_height() / (ICON + 2.0 + TOOL_GAP)).floor() as usize).max(1);
        // (the panel width in `frame_ui` uses the same row count)
        let cols = TOOLBAR.len().div_ceil(rows);
        let mut hovered = String::new();
        ui.horizontal_top(|ui| {
            for c in 0..cols {
                ui.vertical(|ui| {
                    for r in 0..rows {
                        let i = c * rows + r;
                        let Some(t) = TOOLBAR.get(i) else { break };
                        let img = self.icons.get(i).and_then(|x| x.clone());
                        let popup = matches!(t.name, "co" | "bd" | "fi" | "pm");
                        let resp = if popup {
                            let name = t.name;
                            match &img {
                                Some(tex) => {
                                    let im =
                                        egui::Image::new(tex).fit_to_exact_size(Vec2::splat(ICON));
                                    ui.menu_button(im, |ui| self.popup(ui, name)).response
                                }
                                None => ui.menu_button(name, |ui| self.popup(ui, name)).response,
                            }
                        } else {
                            let b = match &img {
                                Some(tex) => egui::Button::image(
                                    egui::Image::new(tex).fit_to_exact_size(Vec2::splat(ICON)),
                                ),
                                None => egui::Button::new(t.name),
                            };
                            let r = ui.add(b.min_size(Vec2::splat(ICON + 2.0)));
                            if r.clicked() {
                                let res = self.core.toolbar(t.name);
                                self.report(res);
                            }
                            r
                        };
                        if resp.hovered() {
                            hovered = t.tip.to_string();
                        }
                        // a tooltip at the pointer (the info bar shows it too, as in Tk)
                        resp.on_hover_text(t.tip);
                    }
                });
            }
        });
        self.tooltip = hovered;
    }

    // ------------------------------------------------------------------ info bar

    fn info_bar(&mut self, ui: &mut egui::Ui) {
        let info = self.core.info();
        ui.horizontal(|ui| {
            if ui
                .button(&info.grid)
                .on_hover_text("grid and snap spacing (click to set the snap spacing)")
                .clicked()
            {
                let r = self.core.eval("xcircuit::promptsnapspace");
                self.report(r);
            }
            ui.separator();
            ui.add_sized([110.0, 18.0], egui::Label::new(&info.coords));
            ui.separator();
            ui.label(format!("mode: {}", info.mode));
            ui.separator();
            ui.label(&info.editing);
            ui.separator();
            let msg = if self.tooltip.is_empty() {
                self.core.status.clone()
            } else {
                self.tooltip.clone()
            };
            ui.add(egui::Label::new(msg).truncate());
        });
    }

    // ------------------------------------------------------------------ canvas

    fn to_user(&self, p: Pos2) -> (f64, f64) {
        let r = self.canvas_rect;
        self.core.view.to_user(
            (p.x - r.min.x) as f64,
            (p.y - r.min.y) as f64,
            r.height() as f64,
        )
    }

    fn to_screen(&self, x: f64, y: f64) -> Pos2 {
        let r = self.canvas_rect;
        let (px, py) = self.core.view.to_canvas(x, y, r.height() as f64);
        Pos2::new(r.min.x + px as f32, r.min.y + py as f32)
    }

    fn input(&mut self, ui: &egui::Ui, resp: &egui::Response) {
        let ctx = ui.ctx().clone();
        let events = ui.input(|i| i.events.clone());
        let rect = self.canvas_rect;
        // a key captured by the Key Bindings window is typing too: it must not act here
        let typing = ctx.egui_wants_keyboard_input() || self.core.capturing_key();
        let menu_open = egui::Popup::is_any_open(&ctx);
        let over = resp.hovered() || self.pressing;
        let mut results: Vec<ToolResult> = Vec::new();
        for ev in events {
            match ev {
                // with the Pan tool the right button drags the page along as it moves
                egui::Event::PointerMoved(p) if self.right_drag.is_some() => {
                    if let Some(last) = self.right_drag.replace(p) {
                        let (a, b) = (self.to_user(last), self.to_user(p));
                        self.core.view.pan(a.0 - b.0, a.1 - b.1);
                    }
                }
                egui::Event::PointerButton {
                    button: egui::PointerButton::Secondary,
                    pressed: false,
                    ..
                } if self.right_drag.is_some() => self.right_drag = None,
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    ..
                } if self.core.preview.cursor == CursorShape::Hand
                    && rect.contains(pos)
                    && resp.hovered() =>
                {
                    self.right_drag = Some(pos);
                }
                egui::Event::PointerMoved(p) if rect.contains(p) || self.pressing => {
                    let (x, y) = self.to_user(p);
                    results.push(self.core.event(ToolEvent::Motion { x, y }));
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    let Some(b) = keys::button(button) else {
                        continue;
                    };
                    if pressed && !(rect.contains(pos) && resp.hovered()) {
                        continue;
                    }
                    if !pressed && !self.pressing {
                        continue;
                    }
                    self.pressing = pressed;
                    let (x, y) = self.to_user(pos);
                    let mods = keys::mods(&modifiers);
                    let e = if pressed {
                        ToolEvent::Press {
                            x,
                            y,
                            button: b,
                            mods,
                        }
                    } else {
                        ToolEvent::Release {
                            x,
                            y,
                            button: b,
                            mods,
                        }
                    };
                    results.push(self.core.event(e));
                }
                // Ctrl+C (Cmd+C) arrives as this, not as a key: run the entry it is on
                egui::Event::Copy if !typing => {
                    let combo = menus::Combo {
                        ctrl: true,
                        alt: false,
                        shift: false,
                        key: "c".into(),
                    };
                    if let Some(path) = self.accel_entry(&combo) {
                        egui::Popup::close_all(&ctx);
                        let res = self.core.run_menu(&path);
                        self.report(res);
                    }
                }
                egui::Event::Text(t) if !typing && over && !menu_open => {
                    let text_mode = matches!(self.core.mode, 8 | 11 | 16);
                    if text_mode {
                        results.extend(text_events(&t).into_iter().map(|e| self.core.event(e)));
                    } else {
                        for c in t.chars() {
                            if let Some(name) = keys::char_name(c) {
                                results.push(self.core.event(ToolEvent::Key {
                                    name,
                                    mods: Default::default(),
                                }));
                            }
                        }
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !typing => {
                    let chord = modifiers.ctrl || modifiers.alt || modifiers.mac_cmd;
                    let Some(name) = keys::key_name(key) else {
                        continue;
                    };
                    // chords and function keys are window-wide (menu accelerators) and
                    // close an open menu; other keys go to the drawing under the pointer
                    let fkey = name.len() > 1 && name.starts_with('F');
                    let global = chord || fkey;
                    if !(over || global) || (menu_open && !global) {
                        continue;
                    }
                    if keys::produces_text(key) && !chord {
                        continue;
                    }
                    let r = self.core.event(ToolEvent::Key {
                        name: name.clone(),
                        mods: keys::mods(&modifiers),
                    });
                    let handled = r.handled;
                    results.push(r);
                    if handled {
                        continue;
                    }
                    let combo = menus::Combo {
                        ctrl: modifiers.ctrl || modifiers.mac_cmd,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        key: name,
                    };
                    if let Some(path) = self.accel_entry(&combo) {
                        egui::Popup::close_all(&ctx);
                        // the engine's "not bound" message is not news
                        if self.core.status.starts_with("Key '") {
                            self.core.status.clear();
                        }
                        let res = self.core.run_menu(&path);
                        self.report(res);
                    }
                }
                _ => {}
            }
        }
        // wheel: pan; Ctrl+wheel or pinch: zoom about the pointer
        if resp.hovered() {
            let (scroll, zoom, hover) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                if let Some(p) = hover {
                    let h = rect.height() as f64;
                    self.core.view.zoom_about(
                        zoom as f64,
                        (p.x - rect.min.x) as f64,
                        (p.y - rect.min.y) as f64,
                        h,
                    );
                    self.core.generation += 1;
                }
            } else if scroll != Vec2::ZERO {
                let s = self.core.view.scale;
                self.core
                    .view
                    .pan(-scroll.x as f64 / s, scroll.y as f64 / s);
                self.core.generation += 1;
            }
        }
        self.core.poll_hold();
        if let Some(d) = self.core.hold_due() {
            ctx.request_repaint_after(d);
        }
        if results.iter().any(|r| r.warp.is_some()) {
            if let Some((x, y)) = self.core.warp.take() {
                let p = self.to_screen(x, y);
                ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(p));
            }
        }
    }

    fn texture(&mut self, ctx: &egui::Context, size: [usize; 2]) {
        let key = (self.core.generation, size);
        if self.drawn == Some(key) && self.texture.is_some() {
            return;
        }
        let ppp = ctx.pixels_per_point() as f64;
        // drawn into the window's own pixels: they have the same layout, and the picture
        // is opaque
        let mut ci = egui::ColorImage::filled(size, Color32::WHITE);
        self.core
            .render_into(size[0] as u32, size[1] as u32, ppp, ci.as_raw_mut());
        match &mut self.texture {
            Some(t) => t.set(ci, egui::TextureOptions::NEAREST),
            None => {
                self.texture = Some(ctx.load_texture("drawing", ci, egui::TextureOptions::NEAREST))
            }
        }
        self.drawn = Some(key);
    }

    /// Recompute the text cursor and highlight decorations when the drawing or the
    /// view changed.
    fn update_overlay(&mut self) {
        let v = self.core.view;
        let key = (
            self.core.generation,
            [
                (v.scale * 1e6) as i64,
                (v.x0 * 1e3) as i64,
                (v.y0 * 1e3 + self.core.canvas.1 * 1e9) as i64,
            ],
        );
        if self.overlay_for == Some(key) {
            return;
        }
        self.overlay_for = Some(key);
        self.cursor_line = self.core.text_cursor();
        self.cursor_end = self.core.text_selection_end();
        let (l, m) = self.core.highlight_overlay();
        self.highlight_lines = l;
        self.highlight_marks = m;
    }

    fn overlay(&self, painter: &egui::Painter) {
        let rect = self.canvas_rect;
        let v = self.core.view;
        let (gridon, axeson, gs, dots, ss) = {
            let e = self.core.script.engine.try_borrow();
            match e {
                Ok(e) => {
                    let gs = e
                        .doc
                        .pages
                        .get(e.doc.page)
                        .map(|p| p.gridspace as f64)
                        .unwrap_or(32.0);
                    (
                        e.settings.gridon,
                        e.settings.axeson,
                        gs,
                        e.settings.grid_dots,
                        e.doc
                            .pages
                            .get(e.doc.page)
                            .map(|p| p.snapspace as f64)
                            .unwrap_or(0.0),
                    )
                }
                Err(_) => (false, false, 32.0, false, 0.0),
            }
        };
        let info_grid = gs;
        let vis = v.visible(rect.width() as f64, rect.height() as f64);
        // dots go on the finest spacing (the snap spacing when it is finer than the grid
        // and still far enough apart to see), so they show where things snap
        let dot_step = if ss > 0.0 && ss < info_grid && ss * v.scale >= 6.0 {
            ss
        } else {
            info_grid
        };
        if gridon && dots && dot_step > 0.0 && dot_step * v.scale >= 6.0 {
            let info_grid = dot_step;
            // a dot at every grid point (capped: a very fine grid on a big window would
            // otherwise draw hundreds of thousands)
            let c = Color32::from_rgba_unmultiplied(110, 110, 170, 95);
            let x0 = (vis.x / info_grid).floor() * info_grid;
            let y0 = (vis.y / info_grid).floor() * info_grid;
            let nx = ((vis.w / info_grid).ceil() as usize + 2).min(2000);
            let ny = ((vis.h / info_grid).ceil() as usize + 2).min(2000);
            if nx * ny <= 60_000 {
                for j in 0..ny {
                    let y = y0 + j as f64 * info_grid;
                    for i in 0..nx {
                        let p = self.to_screen(x0 + i as f64 * info_grid, y);
                        if rect.contains(p) {
                            painter.circle_filled(p, 0.75, c);
                        }
                    }
                }
            }
        } else if gridon && info_grid > 0.0 && info_grid * v.scale >= 6.0 {
            let c = Color32::from_rgba_unmultiplied(120, 120, 200, 50);
            let mut x = (vis.x / info_grid).floor() * info_grid;
            let mut n = 0;
            while x <= vis.x + vis.w && n < 2000 {
                let p = self.to_screen(x, 0.0);
                painter.line_segment(
                    [Pos2::new(p.x, rect.min.y), Pos2::new(p.x, rect.max.y)],
                    Stroke::new(1.0, c),
                );
                x += info_grid;
                n += 1;
            }
            let mut y = (vis.y / info_grid).floor() * info_grid;
            n = 0;
            while y <= vis.y + vis.h && n < 2000 {
                let p = self.to_screen(0.0, y);
                painter.line_segment(
                    [Pos2::new(rect.min.x, p.y), Pos2::new(rect.max.x, p.y)],
                    Stroke::new(1.0, c),
                );
                y += info_grid;
                n += 1;
            }
        }
        if axeson {
            let c = Color32::from_rgba_unmultiplied(200, 150, 80, 140);
            let o = self.to_screen(0.0, 0.0);
            if o.x >= rect.min.x && o.x <= rect.max.x {
                painter.line_segment(
                    [Pos2::new(o.x, rect.min.y), Pos2::new(o.x, rect.max.y)],
                    Stroke::new(1.0, c),
                );
            }
            if o.y >= rect.min.y && o.y <= rect.max.y {
                painter.line_segment(
                    [Pos2::new(rect.min.x, o.y), Pos2::new(rect.max.x, o.y)],
                    Stroke::new(1.0, c),
                );
            }
        }
        let pv = &self.core.preview;
        let sel = Stroke::new(1.0, Color32::from_rgb(220, 120, 20));
        let pt = |p: &rxc_model::Point| self.to_screen(p.x as f64, p.y as f64);
        if let Some(b) = &pv.selbox {
            let pts: Vec<Pos2> = b.iter().map(pt).collect();
            painter.add(egui::Shape::closed_line(pts, sel));
        }
        if let Some(b) = &pv.rescale_box {
            let pts: Vec<Pos2> = b.iter().map(pt).collect();
            painter.add(egui::Shape::closed_line(pts, sel));
        }
        if let Some((a, b)) = &pv.pan {
            painter.line_segment([pt(a), pt(b)], sel);
        }
        for l in &pv.lines {
            painter.line_segment([pt(&l[0]), pt(&l[1])], sel);
        }
        if let Some(p) = &pv.edit_point {
            painter.circle_stroke(pt(p), 4.0, Stroke::new(1.5, Color32::from_rgb(200, 40, 40)));
        }
        let aux = Stroke::new(1.5, Color32::from_rgb(0, 205, 0));
        let at = |p: (f32, f32)| Pos2::new(rect.min.x + p.0, rect.min.y + p.1);
        for l in &self.highlight_lines {
            let pts: Vec<Pos2> = l.iter().map(|p| at(*p)).collect();
            painter.add(egui::Shape::line(pts, Stroke::new(2.0, aux.color)));
        }
        for m in &self.highlight_marks {
            let c = at(*m);
            let d = 4.0;
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], aux);
            painter.line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, -d)], aux);
        }
        for [a, b] in self.cursor_line.iter().chain(self.cursor_end.iter()) {
            painter.line_segment([at(*a), at(*b)], aux);
        }
    }

    fn scrollbars(&mut self, ui: &mut egui::Ui, vbar: Rect, hbar: Rect) {
        let rect = self.canvas_rect;
        let v = self.core.view;
        let vis = v.visible(rect.width() as f64, rect.height() as f64);
        let bb = self.core.bbox().unwrap_or(vis);
        let margin = URect {
            x: bb.x - bb.w * 0.25,
            y: bb.y - bb.h * 0.25,
            w: bb.w * 1.5,
            h: bb.h * 1.5,
        };
        let ext = margin.union(&vis);
        let bg = ui.visuals().extreme_bg_color;
        let fg = ui.visuals().widgets.inactive.bg_fill;
        let painter = ui.painter();
        painter.rect_filled(vbar, 0.0, bg);
        painter.rect_filled(hbar, 0.0, bg);
        // horizontal
        let (s, l) = thumb(ext.x, ext.w, vis.x, vis.w, hbar.width() as f64);
        let ht = Rect::from_min_size(
            Pos2::new(hbar.min.x + s as f32, hbar.min.y + 2.0),
            Vec2::new(l as f32, hbar.height() - 4.0),
        );
        painter.rect_filled(ht, 3.0, fg);
        // vertical: top of the track is the top (high y) of the extent
        let top = ext.y + ext.h;
        let (s, l) = thumb(
            0.0,
            ext.h,
            top - (vis.y + vis.h),
            vis.h,
            vbar.height() as f64,
        );
        let vt = Rect::from_min_size(
            Pos2::new(vbar.min.x + 2.0, vbar.min.y + s as f32),
            Vec2::new(vbar.width() - 4.0, l as f32),
        );
        painter.rect_filled(vt, 3.0, fg);
        let hr = ui.interact(hbar, ui.scope_id().with("hscroll"), Sense::drag());
        if hr.dragged() {
            let d = hr.drag_delta().x as f64 * ext.w / hbar.width().max(1.0) as f64;
            self.core.view.pan(d, 0.0);
            self.core.generation += 1;
        }
        let vr = ui.interact(vbar, ui.scope_id().with("vscroll"), Sense::drag());
        if vr.dragged() {
            let d = vr.drag_delta().y as f64 * ext.h / vbar.height().max(1.0) as f64;
            self.core.view.pan(0.0, -d);
            self.core.generation += 1;
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let vbar = Rect::from_min_max(
            full.min,
            Pos2::new(full.min.x + SCROLL, full.max.y - SCROLL),
        );
        let hbar = Rect::from_min_max(
            Pos2::new(full.min.x + SCROLL, full.max.y - SCROLL),
            full.max,
        );
        let rect = Rect::from_min_max(
            Pos2::new(full.min.x + SCROLL, full.min.y),
            Pos2::new(full.max.x, full.max.y - SCROLL),
        );
        self.canvas_rect = rect;
        self.core
            .set_canvas(rect.width().max(1.0) as f64, rect.height().max(1.0) as f64);
        let resp = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        self.input(ui, &resp);
        self.canvas_rect = rect;
        let ppp = ui.ctx().pixels_per_point();
        let size = [
            ((rect.width() * ppp).round() as usize).clamp(1, MAX_DIM as usize),
            ((rect.height() * ppp).round() as usize).clamp(1, MAX_DIM as usize),
        ];
        self.texture(ui.ctx(), size);
        let painter = ui.painter_at(rect);
        if let Some(t) = &self.texture {
            painter.image(
                t.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        self.update_overlay();
        self.overlay(&painter);
        self.scrollbars(ui, vbar, hbar);
        if resp.hovered() {
            let icon = match self.core.preview.cursor {
                CursorShape::Default | CursorShape::Cross => egui::CursorIcon::Crosshair,
                CursorShape::Arrow => egui::CursorIcon::Default,
                CursorShape::Copy => egui::CursorIcon::Copy,
                CursorShape::Text => egui::CursorIcon::Text,
                CursorShape::Edit => egui::CursorIcon::PointingHand,
                // drawn below where the toolbar's icon is at hand
                CursorShape::Hand => egui::CursorIcon::Grab,
            };
            // Windows has no hand that grabs (it shows a four-arrow cursor), so the
            // toolbar's palm follows the pointer instead
            let palm = (self.core.preview.cursor == CursorShape::Hand)
                .then(|| self.palm())
                .flatten()
                .zip(resp.interact_pointer_pos().or(resp.hover_pos()));
            if let Some((t, at)) = palm {
                painter.image(
                    t,
                    Rect::from_center_size(at, egui::Vec2::splat(PALM_SIZE)),
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            } else {
                ui.ctx().set_cursor_icon(icon);
            }
        }
    }

    /// One frame of the whole window (also run headless by the tests).
    pub fn frame_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // Ctrl+= and Ctrl+- zoom the drawing (menu shortcuts), not the whole interface
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        self.frame += 1;
        if self.frame == 1 && self.shot.is_some() {
            // a screenshot shows the main window only: draw the dialogs inside it
            ctx.set_embed_viewports(true);
        }
        self.load_icons(&ctx);
        self.update_font_menus();
        self.update_shortcuts();
        #[cfg(target_os = "macos")]
        self.native_frame(&ctx);
        if self.core.focus_main {
            self.core.focus_main = false;
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        // the window's close button asks first, as File > Quit does (`quitcheck`)
        if ctx.input(|i| i.viewport().close_requested()) && !self.core.quit && self.shot.is_none() {
            if self.core.unsaved().is_empty() {
                self.core.quit = true;
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.core.quitcheck();
            }
        }
        if self.title_gen != self.core.generation {
            self.title_gen = self.core.generation;
            let t = self.core.title();
            if t != self.title {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
                self.title = t;
            }
        }
        if !self.native_menu_active() {
            egui::Panel::top("menubar").show(ui, |ui| self.menu_bar(ui));
        }
        egui::Panel::bottom("infobar").show(ui, |ui| self.info_bar(ui));
        if self.core.show_toolbar {
            let fill = ui.visuals().panel_fill;
            // exactly as wide as its columns of buttons (the default panel width leaves
            // an empty band at the window's right edge)
            let rows = ((ui.available_height() - 4.0) / (ICON + 2.0 + TOOL_GAP))
                .floor()
                .max(1.0) as usize;
            let cols = TOOLBAR.len().div_ceil(rows).max(1) as f32;
            let width = cols * (ICON + 2.0) + (cols - 1.0) * TOOL_GAP + 4.0 + 1.0;
            let panel = if self.core.toolbar_left {
                egui::Panel::left("toolbar-left")
            } else {
                egui::Panel::right("toolbar")
            };
            panel
                .resizable(false)
                .exact_size(width)
                .frame(egui::Frame::NONE.fill(fill).inner_margin(2))
                .show(ui, |ui| self.toolbar(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.canvas(ui));
        console::show(&ctx, &mut self.core);
        crate::terminal::show(&ctx, &mut self.core.terminal);
        dialogs::show(&ctx, &mut self.core);
        if self.core.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.screenshot(&ctx);
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some(shot) = self.shot.clone() else {
            return;
        };
        if self.frame >= shot.frame && !self.shot_requested {
            self.shot_requested = true;
            let slot = self.shot_image.clone();
            let ctx2 = ctx.clone();
            ctx.request_screenshot(move |img| {
                if let Ok(mut s) = slot.lock() {
                    *s = Some(img);
                }
                ctx2.request_repaint();
            });
        }
        ctx.request_repaint();
        let img = self.shot_image.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = img {
            let r = save_color_image(&img, &shot.path);
            if let Ok(mut s) = self.shot_result.lock() {
                *s = Some(r);
            }
            self.shot = None;
            // a screenshot run quits without the unsaved-changes prompt
            self.core.quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.frame > shot.frame + SHOT_TIMEOUT_FRAMES {
            if let Ok(mut s) = self.shot_result.lock() {
                *s = Some(Err(
                    "no screenshot from the window system (is the window visible?)".into(),
                ));
            }
            self.shot = None;
            self.core.quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// The on/off state of a check-button menu entry (`menus::CHECK_ENTRIES`).
/// The current page's coordinate style (units).
fn coordstyle(e: &rxc_engine::Engine) -> i16 {
    e.doc
        .pages
        .get(e.doc.page)
        .map_or(rxc_model::FRAC_INCH, |p| p.coordstyle)
}

fn menu_check_state(
    path: &str,
    e: &rxc_engine::Engine,
    (shown, left): (bool, bool),
) -> Option<bool> {
    Some(match path {
        "Options > Grid > Grid On/Off" => e.settings.gridon,
        menus::GRID_LINE => !e.settings.grid_dots,
        menus::GRID_DOT => e.settings.grid_dots,
        // the page's units (`coordstyle`)
        "Options > Grid > Units > Decimal Inches" => coordstyle(e) == rxc_model::DEC_INCH,
        "Options > Grid > Units > Fractional Inches" => coordstyle(e) == rxc_model::FRAC_INCH,
        "Options > Grid > Units > Centimeters" => coordstyle(e) == rxc_model::CM,
        "Options > Grid > Units > Internal Units" => coordstyle(e) == rxc_model::INTERNAL_INCHES,
        "Options > Grid > Axes On/Off" => e.settings.axeson,
        "Options > Snap-to > Snap On/Off" => e.settings.snapto,
        menus::TOOLBAR_RIGHT => shown && !left,
        menus::TOOLBAR_LEFT => shown && left,
        menus::TOOLBAR_ENTRY => !shown,
        "Options > Two-Button Mouse" => e.keys.two_button_mouse(),
        _ => return None,
    })
}

/// `RXC_UI_DEBUG` set (not "0"): the window reports on stderr.
#[cfg(target_os = "macos")]
fn debug() -> bool {
    std::env::var("RXC_UI_DEBUG").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The engine events for text typed in a text mode: the text, except that a backslash
/// is its key (XCircuit binds it to "Special", the special-character chooser; the C
/// program receives every typed character as a key event).
pub fn text_events(t: &str) -> Vec<ToolEvent> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in t.chars() {
        if c == '\\' {
            if !run.is_empty() {
                out.push(ToolEvent::Text(std::mem::take(&mut run)));
            }
            out.push(ToolEvent::Key {
                name: "backslash".into(),
                mods: Default::default(),
            });
        } else {
            run.push(c);
        }
    }
    if !run.is_empty() {
        out.push(ToolEvent::Text(run));
    }
    out
}

/// Save an egui image as PNG.
pub fn save_color_image(img: &egui::ColorImage, path: &std::path::Path) -> Result<(), String> {
    let [w, h] = img.resolution();
    let mut out = rxc_render::Image::new(w.max(1) as u32, h.max(1) as u32, [255, 255, 255, 255]);
    for (i, p) in img.pixels().iter().enumerate() {
        let a = p.to_srgba_unmultiplied();
        if let Some(d) = out.data.get_mut(i * 4..i * 4 + 4) {
            d.copy_from_slice(&a);
        }
    }
    std::fs::write(path, rxc_render::encode_png(&out))
        .map_err(|e| format!("{}: {e}", path.display()))
}

impl eframe::App for App {
    /// Runs before each frame, and without one while the window is hidden.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::mcp::run(ctx, &mut self.core);
        crate::simulate::run(ctx, &mut self.core);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.core.mcp.stop();
        self.core.script.sim.stop();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame_ui(ui);
    }
}
