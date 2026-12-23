// SPDX-License-Identifier: MIT
//! Tests of the Text menu's font groups (`allfontbuttons`, Style, Encoding), the
//! backslash key while typing a label, and the native (macOS) menu bar's plan.

use crate::app::{text_events, App};
use crate::core::Core;
use crate::dialogs::Dialog;
use crate::menus::{self, Node};
use crate::native_menu::{items, Plan};
use eframe::egui;
use rxc_engine::tools::{Mods, ToolEvent};
use rxc_engine::Env;
use rxc_model::Kind;
use std::path::PathBuf;

fn core() -> Core {
    let env = Env {
        lib_dirs: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib")],
    };
    let mut c = Core::new(env, None);
    c.set_canvas(800.0, 600.0);
    c
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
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
}

fn app() -> (egui::Context, App) {
    let ctx = egui::Context::default();
    let mut app = App::new(core(), None);
    frame(&ctx, &mut app, Vec::new());
    (ctx, app)
}

fn eval(app: &mut App, t: &str) -> String {
    app.core.eval(t).unwrap_or_else(|e| format!("error: {e}"))
}

fn child<'a>(n: &'a [Node], label: &str) -> Option<&'a Node> {
    n.iter().find(|c| c.label == label)
}

#[test]
fn font_menu_lists_the_families() {
    let (_, app) = app();
    let paths = app.entry_paths();
    let pos = |p: &str| paths.iter().position(|x| x == p);
    for f in ["Times-Roman", "Helvetica", "Courier", "Symbol"] {
        assert!(
            pos(&format!("Text > Font > {f}")).is_some(),
            "{f}: {paths:?}"
        );
    }
    // unique, in load order (`label family -all` without repeats), after Add New Font
    let fonts: Vec<&String> = paths
        .iter()
        .filter(|p| p.starts_with("Text > Font > "))
        .collect();
    assert_eq!(
        fonts,
        [
            "Text > Font > Add New Font",
            "Text > Font > Helvetica",
            "Text > Font > Times-Roman",
            "Text > Font > Courier",
            "Text > Font > Symbol",
        ]
    );
    // the tree: Font, Style, Encoding, then Insert (as `wrapper.tcl` orders them)
    let e = menus::entries_with(&app.core.font_menus());
    let t = menus::tree(&e);
    let text = child(&t, "Text")
        .map(|n| n.children.clone())
        .unwrap_or_default();
    let names: Vec<&str> = text.iter().map(|n| n.label.as_str()).collect();
    let at = |l: &str| names.iter().position(|n| *n == l);
    assert!(at("Font") < at("Style") && at("Style") < at("Encoding"));
    assert!(at("Encoding") < at("Insert"), "{names:?}");
    let style = child(&text, "Style").map(|n| n.children.len());
    assert_eq!(style, Some(10));
    let enc: Vec<String> = child(&text, "Encoding")
        .map(|n| n.children.iter().map(|c| c.label.clone()).collect())
        .unwrap_or_default();
    assert_eq!(enc, ["Standard", "ISOLatin1"]);
}

#[test]
fn choosing_a_family_runs_label_family() {
    let (ctx, mut app) = app();
    assert_eq!(app.menu_check("Text > Font > Helvetica"), Some(true));
    assert_eq!(app.menu_check("Text > Font > Symbol"), Some(false));
    assert_eq!(app.menu_check("Text > Font > Add New Font"), None);
    app.run_entry("Text > Font > Symbol");
    assert_eq!(eval(&mut app, "label family"), "Symbol");
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(app.menu_check("Text > Font > Symbol"), Some(true));
    assert_eq!(app.menu_check("Text > Font > Helvetica"), Some(false));
    // the same through the core's menu runner (accelerators, scripts)
    app.core.run_menu("Text > Font > Courier").ok();
    assert_eq!(eval(&mut app, "label family"), "Courier");
    // style and encoding radio groups follow `label style|encoding`
    app.run_entry("Text > Style > Bold");
    assert_eq!(eval(&mut app, "label style"), "bold");
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(app.menu_check("Text > Style > Bold"), Some(true));
    assert_eq!(app.menu_check("Text > Style > Normal"), Some(false));
    assert_eq!(app.menu_check("Text > Encoding > Standard"), Some(true));
    app.run_entry("Text > Encoding > ISOLatin1");
    assert_eq!(eval(&mut app, "label encoding"), "ISOLatin1");
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(app.menu_check("Text > Encoding > ISOLatin1"), Some(true));
    assert_eq!(eval(&mut app, "label family"), "Courier");
}

#[test]
fn style_changes_the_selected_label() {
    let (_, mut app) = app();
    eval(
        &mut app,
        "set h [label make normal {hello} {0 0}]; deselect; select $h",
    );
    app.run_entry("Text > Style > Italic");
    let mut e = app.core.script.engine.borrow_mut();
    let o = e.top_obj();
    let font = o
        .and_then(|o| e.doc.obj(o))
        .and_then(|o| o.parts.last())
        .and_then(|p| match &p.kind {
            Kind::Label(l) => l.string.iter().find_map(|s| match s {
                rxc_model::StringPart::Font(f) => Some(*f),
                _ => None,
            }),
            _ => None,
        })
        .and_then(|f| e.doc.fonts.get(usize::try_from(f).ok()?))
        .map(|f| f.psname.clone());
    assert_eq!(font.as_deref(), Some("Helvetica-Oblique"));
}

#[test]
fn font_menu_follows_new_fonts() {
    let (ctx, mut app) = app();
    let n = app.entry_paths().len();
    eval(&mut app, "loadfont AVHershey-Simplex");
    frame(&ctx, &mut app, Vec::new());
    let paths = app.entry_paths();
    assert_eq!(paths.len(), n + 1);
    assert!(paths.iter().any(|p| p == "Text > Font > AVHershey-Simplex"));
    // and in the native menu plan, as a check item
    let plan = app.native_plan();
    let it = items(&plan)
        .into_iter()
        .find(|i| i.path == "Text > Font > AVHershey-Simplex")
        .cloned();
    assert!(it.is_some_and(|i| i.check && i.accel.is_none()));
    app.run_entry("Text > Font > AVHershey-Simplex");
    assert_eq!(eval(&mut app, "label family"), "AVHershey-Simplex");
}

#[test]
fn native_plan_mirrors_the_window_menus() {
    let (_, app) = app();
    let plan = app.native_plan();
    let tops: Vec<&str> = plan
        .iter()
        .filter_map(|p| match p {
            Plan::Sub { label, .. } => Some(label.as_str()),
            Plan::Item(_) => None,
        })
        .collect();
    assert_eq!(
        tops,
        ["File", "Edit", "Text", "Options", "Window", "Netlist"]
    );
    let leaves = items(&plan);
    assert_eq!(leaves.len(), app.entry_paths().len());
    for i in &leaves {
        assert_eq!(i.check, app.menu_check(&i.path).is_some(), "{}", i.path);
    }
    // XCircuit's default key bindings are the shortcuts (keybindings.c), not the Tk
    // menus' Ctrl keys: Full View "v", Zoom In "Z", Zoom Out "z", Pan "p"
    let key = |path: &str| {
        leaves
            .iter()
            .find(|i| i.path.ends_with(path))
            .and_then(|i| i.accel.clone())
            .map(|a| (a.cmd, a.shift, a.key))
    };
    assert_eq!(key("> Full View"), Some((false, false, "v".to_string())));
    assert_eq!(key("> Zoom In"), Some((false, true, "z".to_string())));
    assert_eq!(key("> Zoom Out"), Some((false, false, "z".to_string())));
    assert_eq!(key("> Pan"), Some((false, false, "p".to_string())));
    // Move: Rxcircuit's Alt+m (D8), shown as ⌥M
    let mv = leaves
        .iter()
        .find(|i| i.path.ends_with("> Move"))
        .and_then(|i| i.accel.clone());
    assert!(
        mv.is_some_and(|a| a.alt && !a.cmd && a.key == "m"),
        "Move shortcut"
    );
    // the engine's single key for the same function is the item's shortcut (Undo: "u")
    let undo = leaves.iter().find(|i| i.path == "Edit > Undo");
    assert!(undo.is_some_and(
        |i| i.label == "Undo" && i.accel.as_ref().is_some_and(|a| !a.cmd && a.key == "u")
    ));
    // a rebinding of a Ctrl key to another function takes its native accelerator
    let has = |app: &App, path: &str| {
        items(&app.native_plan())
            .iter()
            .any(|i| i.path == path && i.accel.is_some())
    };
    assert!(has(&app, "File > Read XCircuit File"));
    let mut app = app;
    eval(&mut app, "bindkey Control_o {Zoom In}");
    assert!(!has(&app, "File > Read XCircuit File"));
    // and the window draws its menu bar (no native menu headless)
    assert!(!app.native_menu_active());
}

#[test]
fn backslash_splits_typed_text() {
    let key = || ToolEvent::Key {
        name: "backslash".into(),
        mods: Mods::default(),
    };
    assert_eq!(text_events("ab"), vec![ToolEvent::Text("ab".into())]);
    assert_eq!(
        text_events("a\\b"),
        vec![
            ToolEvent::Text("a".into()),
            key(),
            ToolEvent::Text("b".into())
        ]
    );
    assert_eq!(text_events("\\"), vec![key()]);
    assert!(text_events("").is_empty());
}

#[test]
fn backslash_opens_the_chooser_while_typing() {
    let (ctx, mut app) = app();
    let p = egui::pos2(400.0, 350.0);
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
    app.core.toolbar("t").ok();
    let btn = |pressed| egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    frame(&ctx, &mut app, vec![btn(true), btn(false)]);
    assert!(
        matches!(app.core.mode, 11 | 16),
        "typing: {}",
        app.core.mode
    );
    frame(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::Text("a\\".into()),
        ],
    );
    let pending = app.core.script.engine.borrow().special_pending();
    assert!(pending.is_some(), "{}", app.core.status);
    assert!(app
        .core
        .dialogs
        .iter()
        .any(|d| matches!(d, Dialog::Special(_))));
    let text = {
        let mut e = app.core.script.engine.borrow_mut();
        let o = e.top_obj();
        o.and_then(|o| e.doc.obj(o))
            .and_then(|o| o.parts.last())
            .map(|p| match &p.kind {
                Kind::Label(l) => crate::state::printstring(&l.string),
                _ => String::new(),
            })
            .unwrap_or_default()
    };
    assert_eq!(text, "a");
}
