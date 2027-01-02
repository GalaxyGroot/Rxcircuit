// SPDX-License-Identifier: MIT
//! The Simulate and About menus: settings, tutorials, the command catalog, and a
//! simulation that fails to start.

use crate::core::{Core, UiCmd};
use crate::dialogs::Dialog;
use crate::{about, keyfile, menus, rcfile};
use eframe::egui;
use rxc_engine::Env;
use std::path::{Path, PathBuf};

fn core() -> Core {
    let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib");
    Core::new(
        Env {
            lib_dirs: vec![lib],
        },
        None,
    )
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rxc-sim-ui-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn the_simulator_is_a_line_of_the_startup_file() {
    let d = dir("rc");
    let rc = d.join(rcfile::FILE_NAME);
    // a Windows path as it is: Tcl would turn \t and \n into a tab and a new line
    std::fs::write(
        &rc,
        "# mine\nsimulator C:\\tools\\new\\rsvsim.exe\ntoolbar left\n",
    )
    .unwrap();
    let mut c = core();
    c.rcfile = Some(rc.clone());
    c.keyfile = Some(d.join(keyfile::FILE_NAME));
    c.start_up(false, None);
    assert!(c.rc_errors.is_empty(), "{:?}", c.rc_errors);
    assert!(c.toolbar_left);
    assert_eq!(c.script.sim.setting(), "C:\\tools\\new\\rsvsim.exe");
    // the settings window writes the same line and leaves the others
    c.set_simulator("D:\\my tools\\rsvsim").unwrap();
    assert_eq!(c.script.sim.setting(), "D:\\my tools\\rsvsim");
    let text = std::fs::read_to_string(&rc).unwrap();
    assert_eq!(
        text,
        "# mine\nsimulator D:\\my tools\\rsvsim\ntoolbar left\n"
    );
    assert!(c.set_simulator("a\nexec b").is_err());
    c.set_simulator("").unwrap();
    assert_eq!(c.script.sim.setting(), "");
    assert_eq!(
        std::fs::read_to_string(&rc).unwrap(),
        "# mine\ntoolbar left\n"
    );
    // no Tcl command sets it
    assert!(c.eval("simulator /bin/sh").is_err());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn every_tutorial_draws_a_circuit_that_can_be_simulated() {
    for (name, file) in menus::TUTORIALS {
        let mut c = core();
        c.console.input = "typing".into();
        c.run_menu(&format!("About > Tutorials > {name}")).unwrap();
        assert!(c.console.open && c.console.input == "typing");
        let log = format!("{:?}", c.console.lines);
        assert!(log.contains(&format!("Drawn: {name}")), "{file}: {log}");
        let d = dir(file);
        let cwd = crate::core::tcl_quote(&d.to_string_lossy().replace('\\', "/"));
        let net = c.eval("xcircuit::netlist make").unwrap();
        assert!(
            net.contains("nMOS") && net.contains("pMOS"),
            "{file}: {net}"
        );
        assert!(net.contains("nfet nmos level=1"), "{file}, {cwd}: {net}");
        // twice: a second page, no error
        c.run_menu(&format!("About > Tutorials > {name}")).unwrap();
        let log = format!("{:?}", c.console.lines);
        assert_eq!(log.matches("Drawn: ").count(), 2, "{log}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// As in XCircuit: pins red, info labels green, each with an x where it is attached;
/// the x is not in an exported picture.
#[test]
fn pins_and_info_labels_have_their_colors_and_marks() {
    let mut c = core();
    c.eval("label make pin in {0 0}").unwrap();
    c.eval("deselect; label make info spice1:x {0 -200}; deselect; zoom view")
        .unwrap();
    // lines are smoothed: compare the hue
    let count = |img: &rxc_render::Image, hue: fn(i32, i32, i32) -> bool| {
        img.data
            .chunks(4)
            .filter(|p| matches!(p, [r, g, b, _] if hue((*r).into(), (*g).into(), (*b).into())))
            .count()
    };
    let img = c.render(400, 400, 1.0);
    assert!(count(&img, |r, g, b| r > 240 && g < 180 && b < 180) > 5);
    assert!(count(&img, |r, g, b| g > r + 40 && g > b + 20) > 5);
    // far away the text is gone and the mark still has its size
    let mut c = core();
    c.eval("label make pin . {0 0}; deselect").unwrap();
    let reddish = |img: &rxc_render::Image| {
        img.data
            .chunks(4)
            .filter(|p| matches!(p, [r, g, _, _] if *r > 200 && *g < 200))
            .count()
    };
    let mut at = |scale: f64| {
        let half = 200.0 / scale;
        (c.view.scale, c.view.x0, c.view.y0) = (scale, -half, -half);
        reddish(&c.render(400, 400, 1.0))
    };
    let (a, b) = (at(0.1), at(0.02));
    assert!(a > 5 && a.abs_diff(b) < 12, "{a} {b}");
    let mut e = c.script.engine.borrow_mut();
    let opts = rxc_render::RenderOptions::default();
    let page = e.doc.page;
    let img = rxc_render::render_page_rgba(&mut e.doc, &mut rxc_model::params::NoEval, page, &opts);
    assert_eq!(reddish(&img), 0);
}

#[test]
fn a_script_zooms_the_page_it_goes_to() {
    let mut c = core();
    let draw = "page make a; polygon make box {0 0} {2000 2000}; deselect; zoom view";
    c.eval(draw).unwrap();
    let fitted = c.view.scale;
    let mut c = core();
    c.eval(&format!("{draw}; zoom 0.5")).unwrap();
    assert!((c.view.scale / fitted - 0.5).abs() < 1e-6);
}

#[test]
fn a_missing_simulator_is_explained() {
    let d = dir("missing");
    let rc = d.join(rcfile::FILE_NAME);
    std::fs::write(&rc, "simulator /no/such/rsvsim\n").unwrap();
    let mut c = core();
    c.rcfile = Some(rc);
    c.load_rcfile(false);
    let e = c.eval("simulate").unwrap_err();
    assert!(
        e.contains("/no/such/rsvsim") && e.contains("Simulator Settings"),
        "{e}"
    );
    assert!(c.eval("waves").unwrap_err().contains("simulate first"));
    c.ui_cmd(UiCmd::StopSimulation);
    assert_eq!(c.status, "no simulation is running");
    let _ = std::fs::remove_dir_all(&d);
}

/// A drawing's expression is Tcl run while the engine works on the drawing.
#[test]
fn a_drawing_cannot_start_a_simulation() {
    let mut c = core();
    let engine = c.script.engine.clone();
    let held = engine.borrow_mut();
    for cmd in ["simulate", "waves", "simplot a", "rsvsim run"] {
        let e = c.script.eval(cmd).unwrap_err().message();
        assert!(e.contains("being worked on"), "{cmd}: {e}");
    }
    drop(held);
}

#[test]
fn the_catalog_finds_menu_entries_and_commands() {
    let mut c = core();
    c.run_menu("About > Command Catalog...").unwrap();
    let Some(Dialog::Catalog(mut d)) = c.dialogs.pop() else {
        panic!("no catalog");
    };
    let names = |d: &about::CatalogDlg| -> Vec<(bool, String)> {
        d.search()
            .into_iter()
            .filter_map(|i| d.row(i))
            .map(|r| (r.menu, r.name.clone()))
            .collect()
    };
    let all = names(&d);
    assert!(all.iter().filter(|r| r.0).count() > 110);
    assert!(all.iter().filter(|r| !r.0).count() > 50);
    d.query = "simulate".into();
    let v = names(&d);
    assert_eq!(v.first(), Some(&(false, "simulate".to_string())), "{v:?}");
    assert!(
        v.contains(&(true, "Simulate > Run Drawing".to_string())),
        "{v:?}"
    );
    d.query = "SPICE netlist".into();
    d.only = Some(true);
    let v = names(&d);
    assert_eq!(
        v.first(),
        Some(&(true, "Netlist > Write SPICE netlist".into()))
    );
    assert!(v.iter().all(|r| r.0));
    d.query = "no such thing".into();
    assert!(d.search().is_empty());
}

#[test]
fn about_and_help_open_from_the_about_menu() {
    let mut c = core();
    c.run_menu("About > About Rxcircuit").unwrap();
    c.run_menu("Options > Help!").unwrap();
    assert!(c.dialogs.iter().any(|d| matches!(d, Dialog::About)));
    assert!(c.dialogs.iter().any(|d| matches!(d, Dialog::Help)));
}

#[test]
fn components_are_numbered_in_reading_order() {
    let mut c = core();
    // drawn in a mixed order; the upper one first, then left to right
    c.eval(
        "foreach {n at} {a {320 0} b {0 0} c {160 320}} {
             instance make analoglib3::nMOS $at; deselect
         }",
    )
    .unwrap();
    let r = c.eval("checknumbers").unwrap();
    assert!(r.starts_with("Without a number: 3 of 3 parts"), "{r}");
    assert_eq!(c.script.engine.borrow().sel.len(), 3);
    c.eval("deselect").unwrap();
    c.run_menu("Netlist > Auto-number Components").unwrap();
    let r = c.eval("checknumbers").unwrap();
    assert_eq!(r, "All 3 parts have their own number.");
    // the number the part at x y has
    let number = |c: &mut Core, at: &str| -> String {
        let mut e = c.script.engine.borrow_mut();
        let top = e.top_obj().unwrap();
        let parts = &e.doc.obj(top).unwrap().parts;
        let found = parts.iter().find_map(|p| match &p.kind {
            rxc_model::Kind::Instance(i) if format!("{} {}", i.position.x, i.position.y) == at => {
                i.params.iter().find(|p| p.key == "index").cloned()
            }
            _ => None,
        });
        match found.map(|p| p.value) {
            Some(rxc_model::ParamValue::String(v)) => match v.first() {
                Some(rxc_model::StringPart::Text(t)) => String::from_utf8_lossy(t).into(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    };
    let all = |c: &mut Core| ["160 320", "0 0", "320 0"].map(|at| number(c, at));
    assert_eq!(all(&mut c), ["1", "2", "3"]);
    // the number shows in the drawing, as one that the user types does
    c.eval("deselect; zoom view").unwrap();
    let auto = c.render(600, 600, 1.0).data;
    c.eval("netlist autonumber -forget").unwrap();
    for (at, n) in [("160 320", 1), ("0 0", 2), ("320 0", 3)] {
        c.eval(&format!(
            "foreach h [object parts] {{ if {{![catch {{instance $h center}} p] && $p eq {{{at}}}}} {{
                 select $h; parameter set index {n}; deselect }} }}"
        ))
        .unwrap();
    }
    assert_eq!(all(&mut c), ["1", "2", "3"]);
    assert!(auto == c.render(600, 600, 1.0).data);
    // a new part on top takes the next number, then the first one
    c.eval("instance make analoglib3::nMOS {0 640}; deselect; netlist autonumber")
        .unwrap();
    assert_eq!(number(&mut c, "0 640"), "4");
    c.run_menu("Netlist > Component Numbers > Renumber Components...")
        .unwrap();
    let Some(Dialog::Renumber(changes)) = c.dialogs.pop() else {
        panic!("no dialog");
    };
    assert_eq!(changes.len(), 4);
    assert_eq!(changes[0], ("M4".to_string(), "M1".to_string()));
    assert_eq!(number(&mut c, "0 640"), "4", "only asked");
    let r = c.eval("renumber").unwrap();
    assert!(r.starts_with("Renumbered 4: M4 -> M1"), "{r}");
    assert_eq!(all(&mut c), ["2", "3", "4"]);
    assert!(c.eval("netlist make").is_ok());
    c.eval("undo").unwrap();
    assert_eq!(all(&mut c), ["1", "2", "3"]);
    c.eval("redo").unwrap();
    assert!(c.eval("renumber").unwrap().contains("in order already"));
    // the same number twice
    c.eval("deselect; select [lindex [object parts] 0]; parameter set index 2; deselect")
        .unwrap();
    let r = c.eval("checknumbers").unwrap();
    assert!(
        r.contains("more than once") && r.matches("M2 at").count() == 2,
        "{r}"
    );
    c.eval("deselect").unwrap();
    c.run_menu("Netlist > Un-number Components").unwrap();
    assert!(
        c.eval("checknumbers").unwrap().contains("3 of")
            || !c.eval("checknumbers").unwrap().contains("All")
    );
}

#[test]
fn catalog_divider_is_dragged() {
    let c = core();
    let mut d = crate::about::catalog(&c);
    d.only = Some(false);
    let ctx = egui::Context::default();
    let frame = |d: &mut crate::about::CatalogDlg, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(820.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            crate::about::catalog_ui(ui, d);
        });
        out.textures_delta.clear();
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let drag = |d: &mut crate::about::CatalogDlg, from: f32, to: f32| {
        let (a, b) = (egui::pos2(from, 300.0), egui::pos2(to, 300.0));
        frame(d, vec![]);
        frame(d, vec![egui::Event::PointerMoved(a)]);
        frame(d, vec![button(a, true)]);
        frame(d, vec![egui::Event::PointerMoved(b)]);
        frame(d, vec![button(b, false)]);
        frame(d, vec![]);
        d.widths()
    };
    // the Tcl list starts 150 wide; the other list keeps its own width
    let w = drag(&mut d, 161.0, 261.0);
    assert!(w[1].is_some_and(|w| (w - 250.0).abs() < 1.0), "{w:?}");
    assert_eq!(w[0], None);
    // it stops before either side is gone
    let w = drag(&mut d, 261.0, 0.0);
    assert_eq!(w[1], Some(100.0));
}

#[test]
fn pdk_symbols_ask_for_their_folder() {
    let mut c = core();
    c.run_menu("File > Load PDK Symbols...").unwrap();
    if !rxc_script::pdk::is_known() {
        assert!(matches!(c.dialogs.last(), Some(Dialog::File(f)) if f.takes_folder()));
        c.dialogs.pop();
    }
    c.eval("xcircuit::promptloadpdk").unwrap();
    let Some(Dialog::File(mut f)) = c.dialogs.pop() else {
        panic!("no window");
    };
    let top = std::env::temp_dir().join(format!("rxc pdk window {}", std::process::id()));
    let symbols = top.join("sky130A").join("libs.tech").join("xcircuit");
    std::fs::create_dir_all(&symbols).unwrap();
    std::fs::write(symbols.join("dev.lps"), "").unwrap();
    // the folder of the PDKs, the PDK and its symbols are all taken as they are
    for dir in [&top, &top.join("sky130A"), &symbols] {
        f.go(dir.clone());
        let want = crate::dialogs::fill("loadpdk %v", &dir.to_string_lossy());
        assert_eq!(f.folder_command(), Ok(want));
    }
    // a folder without symbols is told, and the window stays
    f.go(top.join("sky130A").join("libs.tech"));
    assert!(f.folder_command().is_err());
    std::fs::remove_dir_all(&top).unwrap();
    let e = c.eval("loadpdk /no/such/folder").unwrap_err();
    assert!(e.contains("no PDK symbols"), "{e}");
}
