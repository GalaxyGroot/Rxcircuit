// SPDX-License-Identifier: MIT
//! Tests of the v0.1.1 window additions: the parameter manager, Load File options,
//! catalog picking on library pages, popup marks, the text cursor, the unsaved-changes
//! prompt, menu accelerators, net highlighting, the special-character chooser and the
//! window title.

use crate::app::App;
use crate::core::{Core, Pending, UiCmd};
use crate::dialogs::{self, Dialog};
use crate::menus::Combo;
use eframe::egui;
use rxc_engine::tools::{Mods, ToolEvent};
use rxc_engine::{Env, InstRef};
use rxc_model::Kind;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn core(file: Option<&str>) -> Core {
    let env = Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    let mut c = Core::new(env, file);
    c.set_canvas(800.0, 600.0);
    c
}

fn example(name: &str) -> String {
    root()
        .join("reference/corpus/examples")
        .join(name)
        .to_string_lossy()
        .to_string()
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

/// Place an instance of a library object with parameters and select it.
fn select_param_instance(c: &mut Core) -> String {
    let h = c
        .eval("deselect; instance make analoglib3::Resistor {0 0}")
        .unwrap();
    c.eval(&format!("deselect; select {h}")).unwrap();
    "analoglib3::Resistor".into()
}

#[test]
fn parameter_manager_lists_values_and_defaults() {
    let mut c = core(Some(&example("vcoblock.ps")));
    let name = select_param_instance(&mut c);
    let l = c.param_list();
    assert!(l.forward, "the selected instance's values");
    assert_eq!(l.object, name);
    assert!(!l.rows.is_empty());
    assert!(l.rows.iter().all(|r| !r.kind.is_empty()), "{:?}", l.rows);
    let v = l.rows.iter().find(|r| r.key == "value").expect("value");
    assert_eq!((v.value.as_str(), v.default.as_str()), ("1.0", "1.0"));
    assert!(!v.instance_value);
    // Apply in the dialog: an instance value, the default stays
    c.eval("xcircuit::parameter set value 4.7 -forward")
        .unwrap();
    let l = c.param_list();
    let v = l.rows.iter().find(|r| r.key == "value").unwrap();
    assert_eq!((v.value.as_str(), v.default.as_str()), ("4.7", "1.0"));
    assert!(v.instance_value);
    c.eval("undo").unwrap();
    let l = c.param_list();
    let v = l.rows.iter().find(|r| r.key == "value").unwrap();
    assert_eq!(v.value, "1.0");
    // the current object (no selection): its own parameters, made and deleted with the
    // commands the dialog runs (undoable)
    c.eval("deselect").unwrap();
    let n0 = c.param_list().rows.len();
    c.eval("xcircuit::parameter make substring foo bar")
        .unwrap();
    let l = c.param_list();
    assert!(!l.forward);
    let row = l
        .rows
        .iter()
        .find(|r| r.key == "foo")
        .expect("new parameter");
    assert_eq!(
        (row.kind.as_str(), row.value.as_str()),
        ("substring", "bar")
    );
    assert_eq!(row.default, "bar");
    c.eval("undo").unwrap();
    assert_eq!(c.param_list().rows.len(), n0);
    // the dialog lays out with rows, and its buttons' commands are well formed
    let ctx = egui::Context::default();
    let mut app = App::new(c, None);
    app.core.eval("xcircuit::prompteditparams").unwrap();
    for _ in 0..2 {
        frame(&ctx, &mut app, Vec::new());
    }
    assert!(matches!(app.core.dialogs.last(), Some(Dialog::Params(_))));
}

#[test]
fn load_file_offers_technology_and_target_library() {
    let mut c = core(None);
    c.eval("xcircuit::promptloadfile").unwrap();
    let Some(Dialog::File(f)) = c.dialogs.last().cloned() else {
        panic!("no file dialog")
    };
    assert!(f.replaces_page);
    assert_eq!(f.choices.len(), 2);
    let tech = &f.choices[0];
    assert!(tech.options.iter().any(|o| o == "all") && tech.options.iter().any(|o| o == "none"));
    let lib = &f.choices[1];
    assert!(lib.options.len() >= 2, "{:?}", lib.options);
    let cmd = dialogs::fill_choices(&f.cmd, &example("analog1.ps"), &f.choices);
    assert!(cmd.contains("-replace") && cmd.contains("-target"), "{cmd}");
    c.eval(&cmd).unwrap();
    assert!(parts(&mut c) > 10);
    // the library load and technology save dialogs have their lists too
    c.eval("xcircuit::promptloadlibrary").unwrap();
    let Some(Dialog::File(f)) = c.dialogs.last().cloned() else {
        panic!()
    };
    assert!(f.cmd.contains("%l") && f.choices.len() == 1);
    c.eval("xcircuit::promptsavetech").unwrap();
    let Some(Dialog::File(f)) = c.dialogs.last().cloned() else {
        panic!()
    };
    assert!(f.cmd.contains("%t") && f.choices.len() == 1);
}

#[test]
fn unsaved_changes_prompt_on_quit_and_load() {
    let mut c = core(None);
    c.eval("quit").unwrap();
    assert!(c.quit, "nothing changed: quits");
    let mut c = core(None);
    c.eval("polygon make box {0 0} {64 64}").unwrap();
    assert!(!c.unsaved().is_empty());
    assert!(c.title().contains('*'), "{}", c.title());
    c.run_menu("File > Quit").unwrap();
    assert!(!c.quit);
    let Some(Dialog::Unsaved(u)) = c.dialogs.last().cloned() else {
        panic!("no prompt: {:?}", c.dialogs)
    };
    assert_eq!(u.pending, Pending::Quit);
    c.finish_pending(&u.pending).unwrap();
    assert!(c.quit, "Discard quits");
    // "quitnocheck" does not ask
    let mut c = core(None);
    c.eval("polygon make box {0 0} {64 64}").unwrap();
    c.eval("quitnocheck").unwrap();
    assert!(c.quit);
    // loading over a changed page asks first, then loads
    let mut c = core(None);
    c.eval("polygon make box {0 0} {64 64}").unwrap();
    let load = crate::dialogs::fill("xcircuit::page load %v", &example("analog1.ps"));
    c.run_over_page(&load).unwrap();
    assert_eq!(parts(&mut c), 1, "not loaded before the answer");
    let Some(Dialog::Unsaved(u)) = c.dialogs.last().cloned() else {
        panic!()
    };
    c.finish_pending(&u.pending).unwrap();
    assert!(parts(&mut c) > 10);
    assert!(!c.title().contains('*'), "{}", c.title());
    assert!(c.title().contains("analog1.ps"), "{}", c.title());
    // Save without a file name opens the save dialog instead of losing the page
    let mut c = core(None);
    c.eval("polygon make box {0 0} {64 64}").unwrap();
    assert_eq!(c.save_changes(), Ok(false));
    assert!(matches!(c.dialogs.last(), Some(Dialog::File(_))));
    // the prompt lays out in a frame
    let ctx = egui::Context::default();
    let mut app = App::new(c, None);
    app.core.ui_cmd(UiCmd::QuitCheck);
    frame(&ctx, &mut app, Vec::new());
    assert!(matches!(app.core.dialogs.last(), Some(Dialog::Unsaved(_))));
}

#[test]
fn popup_marks_follow_selection_and_defaults() {
    let mut c = core(None);
    c.eval("polygon make box {0 0} {64 64}").unwrap();
    c.eval("select [lindex [object parts] 0]").unwrap();
    c.eval("border dashed; fill 50 opaque; border square")
        .unwrap();
    let st = c.style_state();
    assert_eq!(st.line_style(), "dashed");
    assert_eq!(st.fill_amount(), 50);
    assert!(st.style & rxc_model::OPAQUE != 0 && st.style & rxc_model::SQUARECAP != 0);
    assert_eq!(st.elemtype, rxc_model::POLYGON);
    c.eval("color set 1").ok();
    // nothing selected: the defaults
    c.eval("deselect").unwrap();
    let d = c.style_state();
    assert_eq!(d.elemtype, 0);
    assert_eq!(d.line_style(), "solid");
    assert_eq!(d.color, rxc_model::DEFAULTCOLOR);
    // a parameterized property of an element is marked: the parts of a library
    // resistor with position and rotation parameters
    let h = c.eval("instance make analoglib3::Resistor {0 0}").unwrap();
    c.eval(&format!("deselect; select {h}; push selected; deselect"))
        .unwrap();
    let (k, which) = {
        let mut e = c.script.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let ob = e.doc.obj(o).unwrap();
        ob.parts
            .iter()
            .enumerate()
            .find_map(|(k, p)| {
                let ep = p.passed.first()?;
                let op = ob.params.iter().find(|q| q.key == ep.key)?;
                Some((k, op.which))
            })
            .expect("an element with a parameter")
    };
    c.script.engine.borrow_mut().set_selection(vec![k]);
    let st = c.style_state();
    assert!(st.params.contains(&which), "{st:?}");
}

#[test]
fn text_cursor_moves_while_typing() {
    let mut c = core(None);
    c.toolbar("t").unwrap();
    click(&mut c, 100.0, 100.0, 1);
    assert!(c.preview.text_cursor.is_some(), "text mode: {}", c.mode);
    let a = c.text_cursor().expect("cursor line");
    c.event(ToolEvent::Text("Hello".into()));
    let b = c.text_cursor().expect("cursor line");
    assert!(b[0].0 > a[0].0 + 5.0, "{a:?} -> {b:?}");
    assert!((b[0].1 - b[1].1).abs() > 3.0, "a vertical line: {b:?}");
    c.event(ToolEvent::Key {
        name: "Left".into(),
        mods: Mods::default(),
    });
    let l = c.text_cursor().expect("cursor line");
    assert!(l[0].0 < b[0].0, "{b:?} -> {l:?}");
    // drawn by the window
    let ctx = egui::Context::default();
    let mut app = App::new(c, None);
    for _ in 0..2 {
        frame(&ctx, &mut app, Vec::new());
    }
}

#[test]
fn menu_accelerators_come_from_bindings_and_work() {
    let ctx = egui::Context::default();
    let mut app = App::new(core(None), None);
    frame(&ctx, &mut app, Vec::new());
    // engine keys of the same function are shown with the menu's own accelerator
    let undo_keys = app.core.function_keys("Undo");
    assert!(undo_keys.iter().any(|k| k == "u"), "{undo_keys:?}");
    assert_eq!(
        Combo::parse("Ctrl+W"),
        Some(Combo {
            ctrl: true,
            alt: false,
            shift: true,
            key: "w".into()
        })
    );
    assert_eq!(Combo::parse("Ctrl+equal").map(|c| c.key), Some("=".into()));
    let z = Combo::parse("Ctrl+z").unwrap();
    assert_eq!(app.accel_entry(&z).as_deref(), Some("Edit > Undo"));
    // Ctrl+z works window-wide (the pointer is not on the canvas)
    app.core.eval("polygon make box {0 0} {64 64}").unwrap();
    let n = parts(&mut app.core);
    let key = egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl: true,
            ..Default::default()
        },
    };
    frame(&ctx, &mut app, vec![key]);
    assert_eq!(parts(&mut app.core), n - 1, "{}", app.core.status);
}

#[test]
fn highlighted_nets_are_drawn() {
    let mut c = core(Some(&example("analog1.ps")));
    let green = |img: &rxc_render::Image| {
        img.data
            .chunks(4)
            .filter(|p| p[1] > 150 && p[0] < 90 && p[2] < 90)
            .count()
    };
    let before = green(&c.render(400, 300, 1.0));
    // select a wire and highlight its net (Netlist > Highlight Connectivity)
    let wire = {
        let mut e = c.script.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        e.doc
            .obj(o)
            .unwrap()
            .parts
            .iter()
            .position(|p| matches!(p.kind, Kind::Polygon(_)))
            .unwrap()
    };
    c.script.engine.borrow_mut().set_selection(vec![wire]);
    c.run_menu("Netlist > Highlight Connectivity").unwrap();
    c.eval("deselect").unwrap();
    let n = c.script.engine.borrow().highlights.len();
    assert!(n > 0, "{}", c.status);
    let after = green(&c.render(400, 300, 1.0));
    assert!(after > before + 20, "{before} -> {after}");
    let _ = c.highlight_overlay();
    c.run_menu("Netlist > Unhighlight Connectivity").unwrap();
    assert_eq!(green(&c.render(400, 300, 1.0)), before);
}

fn last_label_text(c: &mut Core) -> String {
    let mut e = c.script.engine.borrow_mut();
    let o = e.top_obj().unwrap();
    let l = e.doc.obj(o).unwrap().parts.last().unwrap().clone();
    match &l.kind {
        Kind::Label(l) => crate::state::printstring(&l.string),
        _ => String::new(),
    }
}

fn pending(c: &Core) -> Option<i32> {
    c.script.engine.borrow().special_pending()
}

#[test]
fn special_character_chooser() {
    let mut c = core(None);
    // outside a label there is nothing to insert into
    assert!(c.eval("xcircuit::label insert special").is_err());
    assert!(!c.dialogs.iter().any(|d| matches!(d, Dialog::Special(_))));
    // while typing: the engine waits in the font-catalog mode, the chooser is open
    c.toolbar("t").unwrap();
    click(&mut c, 0.0, 0.0, 1);
    c.eval("xcircuit::label insert special").unwrap();
    assert!(pending(&c).is_some());
    let Some(Dialog::Special(s)) = c.dialogs.last().cloned() else {
        panic!("no chooser: {:?}", c.dialogs)
    };
    assert!(s.present.iter().filter(|p| **p).count() > 90);
    // undefined codes (the font's `nullchar` box) are empty cells: control codes, DEL
    assert!(
        !s.present[1] && !s.present[31] && !s.present[127],
        "no nullchar boxes"
    );
    assert!(
        s.present[b'A' as usize] && s.present[0xa9],
        "real glyphs stay"
    );
    assert_eq!(s.atlas.width, dialogs::CELL * 16);
    assert!(s.atlas.data.chunks(4).any(|p| p[0] < 80), "glyphs drawn");
    // a click on a glyph answers with its code: inserted, chooser closed
    c.eval("xcircuit::label insert special 65").unwrap();
    assert_eq!(pending(&c), None);
    assert!(!c.dialogs.iter().any(|d| matches!(d, Dialog::Special(_))));
    assert_eq!(last_label_text(&mut c), "A");
    // the backslash key (the "Special" function) opens it through a request
    c.event(ToolEvent::Key {
        name: "backslash".into(),
        mods: Mods::default(),
    });
    assert!(pending(&c).is_some(), "{}", c.status);
    assert_eq!(
        c.dialogs
            .iter()
            .filter(|d| matches!(d, Dialog::Special(_)))
            .count(),
        1
    );
    // lays out; Cancel / closing the window answers "no character"
    let ctx = egui::Context::default();
    let mut app = App::new(c, None);
    for _ in 0..2 {
        frame(&ctx, &mut app, Vec::new());
    }
    assert!(matches!(app.core.dialogs.last(), Some(Dialog::Special(_))));
    app.core.eval("xcircuit::label insert special 0").unwrap();
    assert_eq!(pending(&app.core), None);
    assert!(!app
        .core
        .dialogs
        .iter()
        .any(|d| matches!(d, Dialog::Special(_))));
    assert_eq!(last_label_text(&mut app.core), "A");
    assert!(
        matches!(app.core.mode, 11 | 16),
        "back to typing: {}",
        app.core.mode
    );
}

#[test]
fn requests_left_by_tcl_are_carried_out() {
    let mut c = core(Some(&example("analog1.ps")));
    c.eval("xcircuit::action {Page Directory}").unwrap();
    assert!(
        matches!(c.dialogs.last(), Some(Dialog::Pages)),
        "{:?}",
        c.dialogs
    );
    assert!(c.script.engine.borrow().ui_requests.is_empty());
}

#[test]
fn catalog_picks_objects_on_library_pages() {
    let mut c = core(Some(&example("analog1.ps")));
    let n0 = parts(&mut c);
    c.eval("xcircuit::library 1 goto").unwrap();
    assert!(matches!(c.script.engine.borrow().top, InstRef::LibPage(_)));
    // the center of the first library instance
    let (x, y, name) = {
        let mut e = c.script.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let ob = e.doc.obj(o).unwrap();
        let i = ob
            .parts
            .iter()
            .find_map(|p| p.as_instance())
            .unwrap()
            .clone();
        let b = i.bbox;
        (
            (i.position.x as i32 + b.lowerleft.x as i32 + b.width as i32 / 2) as f64,
            (i.position.y as i32 + b.lowerleft.y as i32 + b.height as i32 / 2) as f64,
            e.doc.name(i.thisobject).to_string(),
        )
    };
    assert_eq!(c.catalog_hit(x, y).map(|h| h.1), Some(name.clone()));
    // Button 2 selects in the library and stays there (XCircuit's 3-button layout;
    // macOS starts with the 2-button one)
    if c.script.engine.borrow().keys.two_button_mouse() {
        c.script.engine.borrow_mut().set_two_button_mouse(false);
    }
    click(&mut c, x, y, 2);
    assert!(matches!(c.script.engine.borrow().top, InstRef::LibPage(_)));
    assert_eq!(c.info().selected, 1, "{}", c.status);
    c.eval("deselect").unwrap();
    // Button 1 picks the object: back on the page, it follows the pointer
    click(&mut c, x, y, 1);
    assert!(
        matches!(c.script.engine.borrow().top, InstRef::Page(_)),
        "{}",
        c.status
    );
    assert_ne!(c.mode, 0, "placing");
    let p = c.pointer.unwrap();
    click(&mut c, p.0 + 32.0, p.1, 1);
    if c.mode != 0 {
        c.event(ToolEvent::Finish);
    }
    assert_eq!(parts(&mut c), n0 + 1, "{}", c.status);
    c.eval("undo").unwrap();
    assert_eq!(parts(&mut c), n0);
    // the engine's catalog functions: duplicate the picked object (undoable),
    // next library
    c.eval("xcircuit::library 1 goto").unwrap();
    let libsize = |c: &Core| {
        let e = c.script.engine.borrow();
        match e.top {
            InstRef::LibPage(l) => e.doc.libs.get(l).map(|l| l.objects.len()).unwrap_or(0),
            _ => 0,
        }
    };
    let m0 = libsize(&c);
    c.event(ToolEvent::Motion { x, y });
    c.function("Library Duplicate").unwrap();
    let user = {
        let e = c.script.engine.borrow();
        e.doc.libs.iter().map(|l| l.objects.len()).sum::<usize>()
    };
    c.eval("undo").unwrap();
    let user2 = {
        let e = c.script.engine.borrow();
        e.doc.libs.iter().map(|l| l.objects.len()).sum::<usize>()
    };
    assert_eq!(user, user2 + 1, "duplicated, then undone");
    c.eval("xcircuit::library 1 goto").unwrap();
    assert_eq!(libsize(&c), m0);
    let before = c.script.engine.borrow().top;
    c.function("Next Library").unwrap();
    assert_ne!(c.script.engine.borrow().top, before);
    // Library Move: a drag in the library, dropped by the release
    c.eval("xcircuit::library 1 goto").unwrap();
    c.event(ToolEvent::Motion { x, y });
    c.function("Library Move").unwrap();
    assert_eq!(c.mode, rxc_engine::tools::CATMOVE_MODE);
    c.event(ToolEvent::Cancel);
    assert_ne!(c.mode, rxc_engine::tools::CATMOVE_MODE);
    // renaming in the library is not ported: a clear message
    c.catalog_op("Library Edit", x, y);
    assert!(c.status.contains("not"), "{}", c.status);
}

/// Without multi-viewport support (headless), every dialog and the console fall back
/// to a window inside the main window, and each one is laid out there.
#[test]
fn dialogs_fall_back_to_embedded_windows() {
    let ctx = egui::Context::default();
    assert!(ctx.embed_viewports());
    let mut app = App::new(core(Some(&example("analog1.ps"))), None);
    frame(&ctx, &mut app, Vec::new());
    app.core.console.open = true;
    app.core.ui_cmd(UiCmd::Help);
    app.core.ui_cmd(UiCmd::KeyHelp);
    app.core.ui_cmd(UiCmd::PageDirectory);
    app.core.ui_cmd(UiCmd::LibraryDirectory);
    app.core.ui_cmd(UiCmd::LibraryManager);
    app.core.eval("xcircuit::promptloadfile").unwrap();
    app.core.eval("xcircuit::promptgridspace").unwrap();
    app.core.eval("xcircuit::prompteditparams").unwrap();
    app.core.eval("xcircuit::promptwriteall").unwrap();
    app.core.eval("polygon make box {0 0} {64 64}").unwrap();
    app.core.ui_cmd(UiCmd::QuitCheck);
    app.core.toolbar("t").unwrap();
    click(&mut app.core, 0.0, 0.0, 1);
    app.core.eval("xcircuit::label insert special").unwrap();
    let kinds: Vec<_> = app
        .core
        .dialogs
        .iter()
        .map(std::mem::discriminant)
        .collect();
    // (the library directory and the library manager are one window)
    assert_eq!(kinds.len(), 10);
    for _ in 0..2 {
        frame(&ctx, &mut app, Vec::new());
    }
    for k in &kinds {
        let id = egui::Id::unique(("rxc-dialog", *k));
        assert!(
            ctx.memory(|m| m.area_rect(id)).is_some(),
            "dialog {k:?} not laid out"
        );
    }
    assert!(ctx
        .memory(|m| m.area_rect(egui::Id::unique("rxc-console")))
        .is_some());
    assert_eq!(app.core.dialogs.len(), 10);
}

#[test]
fn only_saving_dialogs_ask_for_a_name() {
    let mut c = core(None);
    for (menu, saves) in [("promptloadfile", false), ("promptsavepage", true)] {
        c.eval(&format!("xcircuit::{menu}")).unwrap();
        let Some(Dialog::File(f)) = c.dialogs.pop() else {
            panic!("no file dialog for {menu}: {:?}", c.dialogs)
        };
        assert_eq!(f.saves(), saves, "{}", f.cmd);
    }
}

#[test]
fn a_path_can_be_typed_or_pasted_in_the_file_windows() {
    let top = std::env::temp_dir().join(format!("rxc-path-{}", std::process::id()));
    let cells = top.join("my cells");
    std::fs::create_dir_all(&cells).unwrap();
    let inv = cells.join("inv.ps");
    std::fs::write(&inv, "").unwrap();
    let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let mut c = core(None);
    let mut open = |name: &str| {
        c.eval(name).unwrap();
        match c.dialogs.pop() {
            Some(Dialog::File(f)) => f,
            d => panic!("no file dialog: {d:?}"),
        }
    };
    let mut f = open("xcircuit::promptloadfile");
    let start = f.dir.clone();
    assert_eq!(f.path_text(), text(&start));
    // a folder shows at once, and the typed text stays as it is
    f.type_path(&text(&top), false);
    assert_eq!((&f.dir, f.path_text()), (&top, text(&top)));
    // a file: its folder, with the file chosen; quotes as Windows copies a path
    let quoted = format!(" \"{}\" ", text(&inv));
    f.type_path(&quoted, false);
    assert_eq!((&f.dir, f.name.as_str()), (&cells, "inv.ps"));
    assert_eq!(f.path_text(), quoted);
    f.type_path(&quoted, true);
    assert_eq!((f.name.as_str(), f.path_text()), ("inv.ps", text(&cells)));
    // relative to the folder typing began in, also letter by letter
    f.type_path("..", true);
    assert_eq!((&f.dir, f.name.as_str()), (&top, ""));
    for t in ["my", "my cells", "my cells/", "my cells/inv.ps"] {
        f.type_path(t, false);
    }
    assert_eq!((&f.dir, f.name.as_str()), (&cells, "inv.ps"));
    // nothing there: told, nothing chosen, and the text stays to be corrected
    f.type_path("my cells/no.ps", false);
    assert!(f.error.is_empty() && f.name.is_empty());
    f.type_path("my cells/no.ps", true);
    assert!(f.error.contains("my cells/no.ps"), "{}", f.error);
    assert_eq!(f.path_text(), "my cells/no.ps");
    // emptied and left: the folder shows again
    f.type_path("", true);
    assert!(f.error.is_empty() && f.path_text() == text(&f.dir));
    f.type_path("~", true);
    assert_eq!(Some(f.dir), crate::rcfile::home());

    // saving: a folder keeps the name, and a new file's name is taken from the path
    let mut f = open("xcircuit::promptsavepage");
    f.name = "a.ps".into();
    f.type_path(&text(&cells), true);
    assert_eq!((&f.dir, f.name.as_str()), (&cells, "a.ps"));
    f.type_path(&text(&top.join("new.ps")), true);
    assert_eq!((&f.dir, f.name.as_str()), (&top, "new.ps"));
    f.type_path(&text(&top.join("no").join("new.ps")), true);
    assert!(f.error.contains("No such"), "{}", f.error);
    std::fs::remove_dir_all(&top).unwrap();
}

#[test]
fn export_pdf_from_the_file_menu() {
    let mut c = core(None);
    c.eval(&format!(
        "xcircuit::page load {{{}}}",
        example("analog1.ps")
    ))
    .unwrap();
    c.run_menu("File > Export > Export PDF").unwrap();
    let Some(Dialog::File(f)) = c.dialogs.pop() else {
        panic!("no file dialog: {:?}", c.dialogs)
    };
    assert!(f.saves(), "{}", f.cmd);
    assert_eq!(f.name, "analog1.pdf");
    assert_eq!(f.choices[0].options, ["Current page", "All pages"]);
    let out = std::env::temp_dir().join(format!("rxc-export-{}.pdf", std::process::id()));
    for pages in ["Current page", "All pages"] {
        let mut choices = f.choices.clone();
        choices[0].value = pages.into();
        let cmd = dialogs::fill_choices(&f.cmd, &out.to_string_lossy(), &choices);
        c.eval(&cmd).unwrap();
        assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"), "{pages}");
        std::fs::remove_file(&out).unwrap();
    }
    // a file that cannot be written is an error
    let bad = out.join("no").join("x.pdf");
    let cmd = dialogs::fill_choices(&f.cmd, &bad.to_string_lossy(), &f.choices);
    assert!(c.eval(&cmd).is_err());
}

/// Open the window of `open` and press Apply with `value` and the choices set.
fn apply_prompt(c: &mut Core, open: &str, value: &str, choices: &[(&str, &str)]) {
    c.eval(open).unwrap();
    let Some(Dialog::Prompt(p)) = c.dialogs.pop() else {
        panic!("no prompt: {:?}", c.dialogs)
    };
    let mut set = p.choices.clone();
    for (key, v) in choices {
        set.iter_mut().find(|ch| ch.key == *key).unwrap().value = (*v).into();
    }
    c.eval(&dialogs::fill_choices(&p.cmd, value, &set)).unwrap();
}

#[test]
fn modify_text_searches_and_replaces() {
    let mut c = core(None);
    let a = c
        .eval("label make normal {{Text {node_in}}} {0 0}")
        .unwrap();
    let b = c
        .eval("label make normal {{Text {node_out}}} {0 96}")
        .unwrap();
    let text = |c: &mut Core, h: &str| c.eval(&format!("label {h} text")).unwrap();
    // only the selected label
    c.eval(&format!("deselect; select {a}")).unwrap();
    apply_prompt(
        &mut c,
        "xcircuit::textmod",
        "node",
        &[("%r", "net"), ("%m", "selected text")],
    );
    assert_eq!(text(&mut c, &a), "net_in");
    assert_eq!(text(&mut c, &b), "node_out");
    // every label of the page
    apply_prompt(
        &mut c,
        "xcircuit::textmod",
        "n",
        &[("%r", "N"), ("%m", "all text in page")],
    );
    assert_eq!(text(&mut c, &a), "Net_in");
    assert_eq!(text(&mut c, &b), "Node_out");
}

#[test]
fn grid_units_show_in_the_readout() {
    let mut c = core(None);
    c.run_menu("Options > Grid > Units > Centimeters").unwrap();
    let g = c.info().grid;
    assert!(g.contains(" cm") && !g.contains(" in"), "{g}");
    c.run_menu("Options > Grid > Units > Decimal Inches")
        .unwrap();
    let g = c.info().grid;
    assert!(g.contains("0.167 in"), "{g}");
    c.run_menu("Options > Grid > Units > Fractional Inches")
        .unwrap();
    let g = c.info().grid;
    assert!(g.contains("1/6 in"), "{g}");
}

#[test]
fn change_technology_takes_the_selected_object() {
    let mut c = core(None);
    select_param_instance(&mut c);
    c.run_menu("Edit > Change Technology").unwrap();
    assert!(
        matches!(c.dialogs.last(), Some(Dialog::Prompt(_))),
        "{:?}",
        c.dialogs
    );
    // nothing that names an object is selected: the window still opens, empty
    c.dialogs.clear();
    c.eval("deselect").unwrap();
    let h = c.eval("polygon make box {0 256} {64 320}").unwrap();
    c.eval(&format!("deselect; select {h}")).unwrap();
    c.run_menu("Edit > Change Technology").unwrap();
    assert!(
        matches!(c.dialogs.last(), Some(Dialog::Prompt(_))),
        "{:?}",
        c.dialogs
    );
}

#[test]
fn kern_takes_x_and_y() {
    let mut c = core(None);
    let h = c.eval("label make normal {{Text {AV}}} {0 0}").unwrap();
    c.eval(&format!("deselect; select {h}")).unwrap();
    assert!(c.function("Edit").is_ok());
    apply_prompt(&mut c, "xcircuit::promptkern", "4,0", &[]);
    let parts = c.eval(&format!("label {h} list")).unwrap();
    assert!(parts.contains("Kern {4 0}"), "{parts}");
}
