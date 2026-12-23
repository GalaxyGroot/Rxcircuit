// SPDX-License-Identifier: MIT
//! Tests of the Key Bindings editor ([`crate::keyedit`]) and the user's key-binding file
//! ([`crate::keyfile`]): changes run as `bindkey`, act on keys and menus, are saved as
//! differences from the defaults, load back, and capturing a key runs nothing.

use crate::app::App;
use crate::core::{Core, UiCmd};
use crate::dialogs::Dialog;
use crate::keyedit::{key_conflicts, KeyOp, KeysDlg};
use crate::keyfile::{self, Op};
use crate::native_menu::items;
use eframe::egui;
use rxc_engine::keys::{binding_diff, string_to_func, string_to_key};
use rxc_engine::tools::{Mods, ToolEvent};
use rxc_engine::Env;
use std::path::PathBuf;

fn core() -> Core {
    let env = Env {
        lib_dirs: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib")],
    };
    let mut c = Core::new(env, None);
    c.set_canvas(800.0, 600.0);
    c
}

/// A fresh key-binding file path in a temporary directory.
fn temp_file(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rxc-keys-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d.join("sub").join(keyfile::FILE_NAME)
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

fn parts(c: &Core) -> usize {
    let mut e = c.script.engine.borrow_mut();
    e.top_obj()
        .and_then(|o| e.doc.obj(o))
        .map(|o| o.parts.len())
        .unwrap_or(0)
}

fn key(c: &mut Core, name: &str) -> bool {
    c.event(ToolEvent::Key {
        name: name.into(),
        mods: Mods::default(),
    })
    .handled
}

fn op(k: &str, f: &str, op: Op) -> KeyOp {
    KeyOp {
        key: string_to_key(k),
        function: string_to_func(f, None),
        op,
    }
}

fn undo_accel(app: &App) -> Option<String> {
    items(&app.native_plan())
        .into_iter()
        .find(|i| i.path == "Edit > Undo")
        .and_then(|i| i.accel.clone())
        .map(|a| a.key)
}

fn keys_dlg(app: &mut App) -> &mut KeysDlg {
    let d = app.core.dialogs.iter_mut().find_map(|d| match d {
        Dialog::Keys(k) => Some(k),
        _ => None,
    });
    match d {
        Some(k) => k,
        None => panic!("no Key Bindings window"),
    }
}

#[test]
fn added_and_removed_bindings_act_and_show_in_menus() {
    let ctx = egui::Context::default();
    let mut app = App::new(core(), None);
    app.core.keyfile = Some(temp_file("act"));
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(undo_accel(&app).as_deref(), Some("u"));
    // remove the default "u", add F5: both through bindkey
    app.core
        .apply_key_ops(&[op("u", "Undo", Op::Forget), op("F5", "Undo", Op::Add(-1))])
        .unwrap();
    assert_eq!(app.core.eval("bindkey -func Undo").as_deref(), Ok("F5"));
    app.core.eval("polygon make box {0 0} {64 64}").unwrap();
    let n = parts(&app.core);
    assert!(!key(&mut app.core, "u"), "u no longer undoes");
    assert_eq!(parts(&app.core), n);
    assert!(key(&mut app.core, "F5"), "{}", app.core.status);
    assert_eq!(parts(&app.core), n - 1, "F5 undid the box");
    // the menus follow at once (same number of bindings: a replacement)
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(undo_accel(&app).as_deref(), Some("F5"));
    assert!(app.core.function_keys("Undo").contains(&"F5".to_string()));
    // reset the function: "u" again, F5 gone
    let ops = app.core.reset_ops(string_to_func("Undo", None));
    assert_eq!(ops.len(), 2);
    app.core.apply_key_ops(&ops).unwrap();
    assert_eq!(app.core.eval("bindkey -func Undo").as_deref(), Ok("u"));
    frame(&ctx, &mut app, Vec::new());
    assert_eq!(undo_accel(&app).as_deref(), Some("u"));
    // reset all after several changes: exactly the defaults, the file has no bindings
    app.core
        .apply_key_ops(&[
            op("z", "Zoom Out", Op::Forget),
            op("Shift_Button3", "Pan", Op::Add(2)),
        ])
        .unwrap();
    app.core.reset_all_keys().unwrap();
    let (a, r) = binding_diff(&app.core.default_bindings(), &app.core.current_bindings());
    assert!(a.is_empty() && r.is_empty(), "{a:?} {r:?}");
    assert_eq!(app.core.current_bindings(), app.core.default_bindings());
    let text = std::fs::read_to_string(app.core.keyfile.clone().unwrap()).unwrap();
    assert!(!text.contains("\nbindkey"), "{text}");
}

#[test]
fn saved_file_round_trips() {
    let path = temp_file("roundtrip");
    let mut c = core();
    c.keyfile = Some(path.clone());
    // nothing changed: no file is written
    c.save_keyfile(&keyfile::Affected::All).unwrap();
    assert!(!path.exists());
    c.apply_key_ops(&[
        op("u", "Undo", Op::Forget),
        op("Control_F5", "Zoom In", Op::Add(-1)),
        op("Shift_Button3", "Pan", Op::Add(2)),
        op("Hold_Shift_Button1", "Move", Op::Add(-1)),
    ])
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# Rxcircuit key bindings"), "{text}");
    for l in [
        "bindkey u Undo forget",
        "bindkey Control_F5 {Zoom In}",
        "bindkey Shift_Button3 Pan 2",
        "bindkey Hold_Shift_Button1 Move",
    ] {
        assert!(text.lines().any(|x| x == l), "{l}: {text}");
    }
    // only the differences: no default binding is copied
    assert!(!text.lines().any(|x| x == "bindkey w Wire"));
    // no temporary file is left
    let dir = path.parent().unwrap();
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    // a new session loads it after the defaults: the same bindings
    let mut d = core();
    d.keyfile = Some(path.clone());
    d.load_keyfile();
    assert!(d.keyfile_errors.is_empty(), "{:?}", d.keyfile_errors);
    assert_eq!(
        binding_diff(&d.default_bindings(), &d.current_bindings()),
        binding_diff(&c.default_bindings(), &c.current_bindings())
    );
    assert_eq!(d.eval("bindkey -func Undo").as_deref(), Ok("<unbound>"));
    assert_eq!(d.eval("bindkey Shift_Button3").as_deref(), Ok("Pan"));
}

#[test]
fn hand_edited_file_reloads_and_keeps_comments() {
    let path = temp_file("hand");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "# my own key bindings\n\
         bindkey F7 Wire   ;# wires on F7\n\
         bindkey F8 {Zoom In}\n\
         bindkey {F9 Box\n",
    )
    .unwrap();
    let mut c = core();
    c.keyfile = Some(path.clone());
    c.load_keyfile();
    // the unclosed brace is reported with its line; the lines before it apply
    assert_eq!(c.keyfile_errors.len(), 1, "{:?}", c.keyfile_errors);
    assert!(
        c.keyfile_errors[0].starts_with("line 4:"),
        "{:?}",
        c.keyfile_errors
    );
    assert!(c.status.contains("error"), "{}", c.status);
    assert_eq!(c.eval("bindkey F7").as_deref(), Ok("Wire"));
    assert_eq!(c.eval("bindkey F8").as_deref(), Ok("Zoom In"));
    // fix it by hand, add a removal and an error in the middle: Reload
    std::fs::write(
        &path,
        "# my own key bindings\n\
         bindkey F7 Wire   ;# wires on F7\n\
         bindkey NoSuchKey Wire\n\
         bindkey F9 Box\n\
         bindkey z {Zoom Out} forget\n",
    )
    .unwrap();
    c.reload_keyfile_if_changed();
    assert_eq!(c.keyfile_errors.len(), 1, "{:?}", c.keyfile_errors);
    assert!(
        c.keyfile_errors[0].starts_with("line 3:"),
        "{:?}",
        c.keyfile_errors
    );
    assert_eq!(c.eval("bindkey F8").as_deref(), Ok("<unbound>"), "reloaded");
    assert_eq!(c.eval("bindkey F9").as_deref(), Ok("Box"));
    assert_eq!(
        c.eval("bindkey -func {Zoom Out}").as_deref(),
        Ok("<unbound>")
    );
    // an edit in the window keeps the user's lines and comments
    c.apply_key_ops(&[op("F9", "Box", Op::Forget), op("F10", "Arc", Op::Add(-1))])
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with(
            "# my own key bindings\nbindkey F7 Wire   ;# wires on F7\nbindkey NoSuchKey Wire\n"
        ),
        "{text}"
    );
    assert!(
        !text.contains("F9"),
        "the removed binding's own line goes: {text}"
    );
    assert!(text.contains("bindkey z {Zoom Out} forget"), "{text}");
    assert!(
        text.contains(keyfile::BEGIN) && text.contains("\nbindkey F10 Arc\n"),
        "{text}"
    );
    // and loads back to the same bindings
    let mut d = core();
    d.keyfile = Some(path);
    d.load_keyfile();
    assert_eq!(d.current_bindings(), c.current_bindings());
}

#[test]
fn capturing_a_key_runs_nothing() {
    let ctx = egui::Context::default();
    let mut app = App::new(core(), None);
    app.core.keyfile = Some(temp_file("capture"));
    frame(&ctx, &mut app, Vec::new());
    app.core.ui_cmd(UiCmd::KeyHelp);
    frame(&ctx, &mut app, Vec::new());
    app.core.eval("polygon make box {0 0} {64 64}").unwrap();
    let n = parts(&app.core);
    // "u" (Undo) pressed over the canvas while the window waits for a key for Box
    keys_dlg(&mut app).start_capture("Box");
    assert!(app.core.capturing_key());
    let p = egui::pos2(400.0, 350.0);
    let u = egui::Event::Key {
        key: egui::Key::U,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::default(),
    };
    frame(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(p),
            u,
            egui::Event::Text("u".into()),
        ],
    );
    assert_eq!(parts(&app.core), n, "u did not undo");
    assert!(!app.core.capturing_key());
    // "u" runs Undo in the same (normal) mode: the window asks first
    let pend = keys_dlg(&mut app).pending.clone().unwrap();
    assert_eq!(pend.key, string_to_key("u"));
    assert_eq!(pend.conflicts, vec!["Undo".to_string()]);
    assert_eq!(app.core.eval("bindkey u").as_deref(), Ok("Undo"));
    // a chord: Ctrl+z (Undo's menu accelerator) is captured, not run
    keys_dlg(&mut app).pending = None;
    keys_dlg(&mut app).start_capture("Box");
    let cz = egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            ctrl: true,
            ..Default::default()
        },
    };
    frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p), cz]);
    assert_eq!(parts(&app.core), n, "Ctrl+z did not undo");
    // Control_z is free: bound at once
    assert_eq!(app.core.eval("bindkey Control_z").as_deref(), Ok("Box"));
    // Shift + right button in the capture box
    keys_dlg(&mut app).start_capture("Pan");
    frame(&ctx, &mut app, Vec::new());
    let pad = keys_dlg(&mut app).pad.unwrap();
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let btn = |pressed| egui::Event::PointerButton {
        pos: pad.center(),
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: shift,
    };
    frame(
        &ctx,
        &mut app,
        vec![
            egui::Event::PointerMoved(pad.center()),
            btn(true),
            btn(false),
        ],
    );
    // Pan takes a value: the window asks for it
    let pend = keys_dlg(&mut app).pending.clone().unwrap();
    assert_eq!(rxc_engine::keys::key_to_string(pend.key), "Shift_Button3");
    assert!(pend.takes_value);
    assert_eq!(parts(&app.core), n);
}

#[test]
fn conflicts_follow_the_event_modes() {
    let c = core();
    let k = c.current_bindings();
    let f = |n: &str| string_to_func(n, None);
    // "u" is Undo (normal mode): Box conflicts, Text Left (text modes) does not
    let (cf, _) = key_conflicts(&k, string_to_key("u"), f("Box"));
    assert_eq!(cf, vec!["Undo".to_string()]);
    let (cf, other) = key_conflicts(&k, string_to_key("u"), f("Text Left"));
    assert!(cf.is_empty());
    assert_eq!(other, vec!["Undo".to_string()]);
    // Delete: Text Delete (text), Delete Point (edit), Delete (normal)
    let (cf, other) = key_conflicts(&k, string_to_key("Delete"), f("Wire"));
    assert_eq!(cf, vec!["Delete".to_string()]);
    assert_eq!(other.len(), 2, "{other:?}");
}
