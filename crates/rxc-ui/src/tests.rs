// SPDX-License-Identifier: MIT
//! Headless tests of the window: the core driven like the window drives it, menu
//! coverage over the whole function catalog, the console, and whole egui frames run
//! without a window.

use crate::app::App;
use crate::core::{tcl_quote, Core, UiCmd};
use crate::dialogs::Dialog;
use crate::menus::{self, Action};
use eframe::egui;
use rxc_engine::tools::{Mods, ToolEvent};
use rxc_engine::Env;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn env() -> Env {
    Env {
        lib_dirs: vec![root().join("runtime/lib")],
    }
}

fn example(name: &str) -> String {
    root()
        .join("reference/corpus/examples")
        .join(name)
        .to_string_lossy()
        .to_string()
}

fn core(file: Option<&str>) -> Core {
    let mut c = Core::new(env(), file);
    c.set_canvas(800.0, 600.0);
    c
}

fn parts(c: &mut Core) -> usize {
    let mut e = c.script.engine.borrow_mut();
    let o = e.top_obj().unwrap();
    e.doc.obj(o).unwrap().parts.len()
}

fn click(c: &mut Core, x: f64, y: f64, button: u8) {
    let mods = Mods::default();
    c.event(ToolEvent::Motion { x, y });
    c.event(ToolEvent::Press { x, y, button, mods });
    c.event(ToolEvent::Release { x, y, button, mods });
}

#[test]
fn loads_and_fits() {
    let mut c = core(Some(&example("analog1.ps")));
    assert!(c.status.contains("analog1"), "{}", c.status);
    let bb = c.bbox().unwrap();
    let vis = c.view.visible(800.0, 600.0);
    assert!(vis.x <= bb.x && vis.x + vis.w >= bb.x + bb.w);
    assert!(vis.y <= bb.y && vis.y + vis.h >= bb.y + bb.h);
    // the whole 800 x 600 canvas the view was fitted for
    let img = c.render(800, 600, 1.0);
    assert_eq!((img.width, img.height), (800, 600));
    assert!(img.data.chunks(4).any(|p| p[0] < 100), "nothing drawn");
}

#[test]
fn draw_on_an_empty_page_and_browse_a_library() {
    // a new, empty page used to be fitted at the maximum zoom: nothing could be drawn
    let mut c = core(None);
    assert!(c.view.scale <= 0.75 + 1e-9, "usable zoom: {}", c.view.scale);
    let n0 = parts(&mut c);
    c.toolbar("b").unwrap();
    click(&mut c, 0.0, 0.0, 1);
    c.event(ToolEvent::Motion { x: 160.0, y: 96.0 });
    click(&mut c, 160.0, 96.0, 1);
    if c.mode != 0 {
        c.event(ToolEvent::Finish);
    }
    assert_eq!(parts(&mut c), n0 + 1, "a box was drawn on the empty page");
    // a library page is laid out in rows for the window and fitted readably
    c.eval("xcircuit::library 1 goto").unwrap();
    c.fit();
    let bb = c.bbox().unwrap();
    assert!(
        bb.w > 600.0 && bb.h < 4000.0,
        "rows, not one column: {bb:?}"
    );
    assert!(c.view.scale > 0.1, "symbols readable: {}", c.view.scale);
}

#[test]
fn right_button_selects_with_two_button_mouse() {
    let mut c = core(None);
    let two = |c: &Core| c.script.engine.borrow().keys.two_button_mouse();
    if cfg!(target_os = "macos") {
        assert!(two(&c), "macOS starts with the 2-button bindings");
    }
    if !two(&c) {
        c.ui_cmd(UiCmd::TwoButtonMouse);
    }
    assert!(two(&c));
    // a box, then a right click on its edge selects it
    c.toolbar("b").unwrap();
    click(&mut c, 0.0, 0.0, 1);
    c.event(ToolEvent::Motion { x: 160.0, y: 96.0 });
    click(&mut c, 160.0, 96.0, 1);
    if c.mode != 0 {
        c.event(ToolEvent::Finish);
    }
    c.eval("xcircuit::deselect").unwrap();
    assert!(c.script.engine.borrow().sel.is_empty());
    click(&mut c, 80.0, 0.0, 3);
    assert_eq!(
        c.script.engine.borrow().sel.len(),
        1,
        "right click selected the box"
    );
    // and the toggle goes back to XCircuit's 3-button layout
    c.ui_cmd(UiCmd::TwoButtonMouse);
    assert!(!two(&c));
}

#[test]
fn grid_style_and_toolbar_from_the_options_menu() {
    let mut c = core(None);
    let dots = |c: &Core| c.script.engine.borrow().settings.grid_dots;
    assert!(!dots(&c), "lines by default, as XCircuit");
    c.run_menu(menus::GRID_DOT).unwrap();
    assert!(dots(&c));
    c.run_menu(menus::GRID_DOT).unwrap();
    assert!(dots(&c), "choosing it again keeps dots");
    c.run_menu(menus::GRID_LINE).unwrap();
    assert!(!dots(&c));
    let mut app = App::new(core(None), None);
    assert_eq!(app.menu_check(menus::GRID_LINE), Some(true));
    assert_eq!(app.menu_check(menus::GRID_DOT), Some(false));
    // the units: XCircuit's "Grid type/display" shown as "Units", current one checked
    // (a new page is in internal units, as `config coordstyle` reports)
    assert_eq!(
        app.menu_check("Options > Grid > Units > Internal Units"),
        Some(true)
    );
    app.run_entry("Options > Grid > Grid type/display > Centimeters");
    assert_eq!(
        app.menu_check("Options > Grid > Units > Centimeters"),
        Some(true)
    );
    assert_eq!(
        app.menu_check("Options > Grid > Units > Fractional Inches"),
        Some(false)
    );
    // Show Toolbar toggles; XCircuit's old "Disable Toolbar" path still works
    assert!(c.show_toolbar);
    c.run_menu("Options > Show Toolbar").unwrap();
    assert!(!c.show_toolbar);
    c.run_menu("Options > Show Toolbar").unwrap();
    assert!(c.show_toolbar);
    c.run_menu("Options > Disable Toolbar").unwrap();
    assert!(!c.show_toolbar);
    assert_eq!(app.menu_check("Options > Show Toolbar"), Some(true));
}

#[test]
fn add_libraries_from_the_libraries_window() {
    let mut c = core(None);
    let libs = |c: &Core| c.script.engine.borrow().doc.libs.len();
    let n0 = libs(&c);
    // "Load library…": the command its file dialog runs, with a library file
    let f = root().join("runtime/lib/musiclib.lps");
    let cmd = "set ::rxc_newlib [llength [xcircuit::library directory list]]; \
               xcircuit::library make; xcircuit::library $::rxc_newlib load %v"
        .replace("%v", &tcl_quote(&f.to_string_lossy()));
    c.eval(&cmd).unwrap();
    assert_eq!(libs(&c), n0 + 1, "a new library");
    let objs = c
        .eval("llength [xcircuit::library $::rxc_newlib list]")
        .unwrap();
    assert!(
        objs.parse::<usize>().unwrap_or(0) > 10,
        "loaded: {objs} objects"
    );
    // the User Library stays last
    let dir = c
        .eval("lindex [xcircuit::library directory list] end")
        .unwrap();
    assert_eq!(dir, "User Library");
    // "New library": an empty one
    c.eval("xcircuit::library make").unwrap();
    assert_eq!(libs(&c), n0 + 2);
}

#[test]
fn one_library_window_for_directory_and_manager() {
    let mut c = core(None);
    c.ui_cmd(UiCmd::LibraryDirectory);
    c.ui_cmd(UiCmd::LibraryManager);
    let libs: Vec<_> = c
        .dialogs
        .iter()
        .filter_map(|d| match d {
            Dialog::Library { lib } => Some(*lib),
            _ => None,
        })
        .collect();
    assert_eq!(libs, vec![0], "a single library window");
    // opened while a library page is shown, it starts at that library
    c.eval("xcircuit::library 2 goto").unwrap();
    c.ui_cmd(UiCmd::LibraryDirectory);
    assert!(c
        .dialogs
        .iter()
        .any(|d| matches!(d, Dialog::Library { lib: 1 })));
}

#[test]
fn library_manager_previews_objects() {
    let mut c = core(None);
    // the Generic library holds analog::resistor at startup
    let img = c.preview_object(0, "analog::resistor", 200, 200).unwrap();
    assert_eq!((img.width, img.height), (200, 200));
    let ink = img.data.chunks(4).filter(|p| p[0] < 128).count();
    assert!(ink > 100, "the resistor is drawn: {ink} dark pixels");
    // the drawing is centered: ink on both halves
    let left = img
        .data
        .chunks(4)
        .enumerate()
        .filter(|(i, p)| i % 200 < 100 && p[0] < 128)
        .count();
    assert!(left > 0 && left < ink, "centered: {left}/{ink}");
    assert!(c.preview_object(0, "no::such", 200, 200).is_none());
    if let Some(d) = std::env::var_os("RXC_PREVIEW_DUMP") {
        for (lib, n) in [
            (0, "analog::nmos"),
            (0, "digital::nand"),
            (1, "analoglib3::pMOS1finger"),
        ] {
            if let Some(img) = c.preview_object(lib, n, 300, 300) {
                let _ = std::fs::write(
                    std::path::Path::new(&d).join(format!("{}.png", n.replace("::", "_"))),
                    rxc_render::encode_png(&img),
                );
            }
        }
    }
}

#[test]
fn library_manager_places_in_view() {
    // picking in the Library Manager window: the pointer was last at the canvas edge
    let mut c = core(None);
    c.event(ToolEvent::Motion {
        x: -5000.0,
        y: -5000.0,
    });
    let n0 = parts(&mut c);
    c.place("analog::resistor").unwrap();
    assert!(c.focus_main, "the drawing is brought to the front");
    assert_eq!(parts(&mut c), n0 + 1, "the object follows the pointer");
    let pos = {
        let mut e = c.script.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let obj = e.doc.obj(o).unwrap();
        match &obj.parts.last().unwrap().kind {
            rxc_model::Kind::Instance(i) => (i.position.x as f64, i.position.y as f64),
            _ => panic!("not an instance"),
        }
    };
    let vis = c.view.visible(800.0, 600.0);
    assert!(
        vis.x <= pos.0 && pos.0 <= vis.x + vis.w && vis.y <= pos.1 && pos.1 <= vis.y + vis.h,
        "placed in view: {pos:?} {vis:?}"
    );
    // a click places it
    let (x, y) = pos;
    click(&mut c, x, y, 1);
    assert_eq!(c.mode, 0);
    assert_eq!(parts(&mut c), n0 + 1);
}

#[test]
fn wire_box_undo_through_the_toolbar() {
    let mut c = core(Some(&example("analog1.ps")));
    let n0 = parts(&mut c);
    // toolbar "draw wire": the left button draws wires
    c.toolbar("w").unwrap();
    click(&mut c, 0.0, 0.0, 1);
    assert_ne!(c.mode, 0, "wire mode");
    c.event(ToolEvent::Motion { x: 64.0, y: 0.0 });
    click(&mut c, 64.0, 0.0, 1);
    click(&mut c, 64.0, 64.0, 1);
    // the right button ends the wire (C: Button3 = Finish Element / Cancel Last)
    c.event(ToolEvent::Key {
        name: "Return".into(),
        mods: Mods::default(),
    });
    if c.mode != 0 {
        c.event(ToolEvent::Finish);
    }
    assert_eq!(c.mode, 0);
    assert_eq!(parts(&mut c), n0 + 1);
    // box
    c.toolbar("b").unwrap();
    click(&mut c, 100.0, 100.0, 1);
    c.event(ToolEvent::Motion { x: 200.0, y: 150.0 });
    click(&mut c, 200.0, 150.0, 1);
    if c.mode != 0 {
        c.event(ToolEvent::Finish);
    }
    assert_eq!(parts(&mut c), n0 + 2);
    // Edit > Undo twice restores the drawing
    c.run_menu("Edit > Undo").unwrap();
    c.run_menu("Edit > Undo").unwrap();
    assert_eq!(parts(&mut c), n0);
    c.run_menu("Edit > Redo").unwrap();
    assert_eq!(parts(&mut c), n0 + 1);
}

#[test]
fn select_rotate_delete_cancel() {
    let mut c = core(Some(&example("analog1.ps")));
    let n0 = parts(&mut c);
    c.eval("select [lindex [object parts] 0]").unwrap();
    assert_eq!(c.info().selected, 1);
    c.toolbar("cw").unwrap();
    c.toolbar("d2").unwrap();
    assert_eq!(parts(&mut c), n0 - 1);
    // a cancelled wire leaves nothing
    c.toolbar("w").unwrap();
    click(&mut c, 10.0, 10.0, 1);
    c.event(ToolEvent::Motion { x: 90.0, y: 10.0 });
    c.event(ToolEvent::Cancel);
    assert_eq!(parts(&mut c), n0 - 1);
    assert_eq!(c.mode, 0);
    c.eval("undo").unwrap();
    c.eval("undo").unwrap();
    assert_eq!(parts(&mut c), n0);
}

#[test]
fn view_commands_and_requests() {
    let mut c = core(Some(&example("analog1.ps")));
    let s0 = c.view.scale;
    c.run_menu("Window > Zoom In").unwrap();
    assert!((c.view.scale / s0 - 1.5).abs() < 1e-9);
    c.eval("zoom out").unwrap();
    assert!((c.view.scale / s0 - 1.0).abs() < 1e-9);
    c.eval("zoom 2").unwrap();
    c.run_menu("Window > Full View").unwrap();
    assert!((c.view.scale - s0).abs() < 1e-9);
    assert_eq!(c.eval("zoom factor").unwrap(), "1.5");
    assert!(c.eval("zoom -1").is_err());
    c.eval("pan {100 200}").unwrap();
    let (x, y) = c.view.to_user(400.0, 300.0, 600.0);
    assert!((x - 100.0).abs() < 1e-6 && (y - 200.0).abs() < 1e-6);
    // the zoom keys go through the engine's bindings and come back as requests
    let s1 = c.view.scale;
    c.event(ToolEvent::Motion { x: 0.0, y: 0.0 });
    c.event(ToolEvent::Key {
        name: "Z".into(),
        mods: Mods::default(),
    });
    assert!((c.view.scale - s1).abs() > 1e-9, "{}", c.status);
    // pages and pushes keep a view each
    c.eval("page 2").ok();
}

#[test]
fn console_runs_scripts() {
    let mut c = core(None);
    c.console.input = "set x 0\nforeach i {1 2 3} {\n  incr x $i\n}\nputs \"sum $x\"".into();
    crate::console::submit(&mut c);
    let text: Vec<String> = c.console.lines.iter().map(|(_, l)| l.clone()).collect();
    assert!(text.iter().any(|l| l == "sum 6"), "{text:?}");
    assert!(text.iter().any(|l| l.starts_with("% set x 0")));
    c.console.input = "expr {6 * 7}".into();
    crate::console::submit(&mut c);
    assert_eq!(c.console.lines.last().unwrap().1, "42");
    c.console.input = "nosuchcommand".into();
    crate::console::submit(&mut c);
    assert_eq!(
        c.console.lines.last().unwrap().0,
        crate::console::LineKind::Error
    );
    // history
    c.console.browse(true);
    assert_eq!(c.console.input, "nosuchcommand");
    c.console.browse(true);
    assert_eq!(c.console.input, "expr {6 * 7}");
    c.console.browse(false);
    c.console.browse(false);
    assert_eq!(c.console.input, "");
    // completeness: an open brace waits for more input
    assert!(!crate::console::complete(&mut c, "if {1} {"));
    assert!(crate::console::complete(&mut c, "if {1} {}"));
    // a drawing command from the console is undoable
    let n0 = parts(&mut c);
    c.console.input = "polygon make box {0 0} {64 64}".into();
    crate::console::submit(&mut c);
    assert_eq!(parts(&mut c), n0 + 1);
    c.console.input = "undo".into();
    crate::console::submit(&mut c);
    assert_eq!(parts(&mut c), n0);
}

#[test]
fn dialogs_run_their_commands() {
    let mut c = core(Some(&example("analog1.ps")));
    c.eval("xcircuit::promptgridspace").unwrap();
    let Some(Dialog::Prompt(p)) = c.dialogs.last().cloned() else {
        panic!("no prompt: {:?}", c.dialogs)
    };
    assert!(p.cmd.contains("config grid spacing"));
    c.eval(&crate::dialogs::fill(&p.cmd, "64")).unwrap();
    let g: f64 = c.eval("config grid space").unwrap().parse().unwrap();
    assert_eq!(g, 64.0);
    c.eval("xcircuit::promptloadfile").unwrap();
    assert!(matches!(c.dialogs.last(), Some(Dialog::File(_))));
    c.ui_cmd(UiCmd::KeyHelp);
    assert!(
        matches!(c.dialogs.last(), Some(Dialog::Keys(_))),
        "no key help"
    );
    assert!(c.current_bindings().list.len() > 50);
    assert_eq!(c.eval("bindkey -func Wire").as_deref(), Ok("w"));
    assert_eq!(tcl_quote("a b"), "{a b}");
    assert_eq!(tcl_quote("/x/y.ps"), "/x/y.ps");
    assert_eq!(tcl_quote("a}b"), "a\\}b");
    assert_eq!(
        crate::dialogs::fill("source %v", "my file.tcl"),
        "source {my file.tcl}"
    );
}

/// P8-2 acceptance: every menu entry of the catalog is reachable or explicitly marked
/// unsupported with a reason. Each reachable entry is run once (on a fresh window with
/// a drawing loaded); an "invalid command name" error would mean the entry is not
/// really reachable.
#[test]
fn every_catalog_menu_entry_is_reachable() {
    let entries = menus::entries();
    let catalog: Vec<_> = entries.iter().filter(|e| e.catalog).collect();
    assert_eq!(catalog.len(), 111);
    let mut reachable = 0;
    let mut unsupported = Vec::new();
    let mut errors = Vec::new();
    for e in &catalog {
        if let Action::Unsupported(why) = &e.action {
            assert!(!why.is_empty());
            unsupported.push(format!("{}: {why}", e.path));
            continue;
        }
        reachable += 1;
        if e.path == "File > Quit" || e.path == "File > Close Window" {
            let mut c = core(None);
            c.run_menu(&e.path).unwrap();
            assert!(c.quit, "{}", e.path);
            continue;
        }
        let mut c = core(Some(&example("analog1.ps")));
        // something selected, as most entries act on the selection
        let _ = c.eval("select [lindex [object parts] 0]");
        if let Err(msg) = c.run_menu(&e.path) {
            if msg.contains("invalid command name") {
                errors.push(format!("{}: {msg}", e.path));
            }
        }
    }
    println!(
        "menu coverage: {reachable} reachable, {} unsupported (of {})",
        unsupported.len(),
        catalog.len()
    );
    for u in &unsupported {
        println!("  unsupported: {u}");
    }
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(reachable + unsupported.len(), catalog.len());
    assert!(unsupported.is_empty(), "{unsupported:#?}");
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1100.0, 760.0),
        )),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.frame_ui(ui));
    out.textures_delta.clear();
    out
}

/// Whole frames without a window: menus, toolbar, canvas, console and dialogs are
/// laid out; pointer events in the canvas reach the engine's tools.
#[test]
fn headless_frames_drive_tools() {
    let ctx = egui::Context::default();
    let mut app = App::new(core(Some(&example("analog1.ps"))), None);
    for _ in 0..3 {
        let out = frame(&ctx, &mut app, Vec::new());
        assert!(!out.shapes.is_empty());
    }
    let n0 = parts(&mut app.core);
    app.core.toolbar("b").unwrap();
    // the canvas is right of the vertical scrollbar, below the menu bar
    let p1 = egui::pos2(300.0, 300.0);
    let p2 = egui::pos2(420.0, 380.0);
    let btn = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p1)]);
    frame(&ctx, &mut app, vec![btn(p1, true), btn(p1, false)]);
    assert_ne!(app.core.mode, 0, "box mode after the first click");
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p2)]);
    frame(&ctx, &mut app, vec![btn(p2, true), btn(p2, false)]);
    for _ in 0..2 {
        frame(&ctx, &mut app, Vec::new());
    }
    assert_eq!(app.core.mode, 0, "box finished");
    assert_eq!(parts(&mut app.core), n0 + 1);
    // the key "u" (Undo in XCircuit's bindings) through the text event
    frame(
        &ctx,
        &mut app,
        vec![egui::Event::PointerMoved(p1), egui::Event::Text("u".into())],
    );
    assert_eq!(parts(&mut app.core), n0);
    // the console and dialogs lay out too
    app.core.console.open = true;
    app.core.ui_cmd(UiCmd::Help);
    app.core.ui_cmd(UiCmd::KeyHelp);
    app.core.ui_cmd(UiCmd::PageDirectory);
    app.core.ui_cmd(UiCmd::LibraryManager);
    app.core.eval("xcircuit::promptloadfile").unwrap();
    app.core.eval("xcircuit::prompteditparams").unwrap();
    for _ in 0..2 {
        let out = frame(&ctx, &mut app, Vec::new());
        assert!(!out.shapes.is_empty());
    }
    assert_eq!(app.core.dialogs.len(), 6);
}

#[test]
fn selection_is_drawn_in_the_select_color() {
    let mut c = core(Some(&example("analog1.ps")));
    let colored = |img: &rxc_render::Image| {
        img.data
            .chunks(4)
            .filter(|p| {
                let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
                (r - g).abs() > 60 || (g - b).abs() > 60 || (r - b).abs() > 60
            })
            .count()
    };
    let before = colored(&c.render(400, 300, 1.0));
    c.eval("select [object parts]").unwrap();
    let after = colored(&c.render(400, 300, 1.0));
    assert!(after > before + 100, "{before} -> {after}");
    // rendering restores the colors
    c.eval("deselect").unwrap();
    assert_eq!(colored(&c.render(400, 300, 1.0)), before);
}
