// SPDX-License-Identifier: MIT
//! The Tcl console's tkcon-like behaviour: selection and clipboard on the input line,
//! the right-click menu, find, history words, and the fixes found by its audit.

use crate::console::{self, LineKind, Op};
use crate::core::Core;
use crate::dialogs::Dialog;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2};
use rxc_engine::Env;
use std::path::PathBuf;

fn core() -> Core {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    Core::new(
        Env {
            lib_dirs: vec![root.join("runtime/lib")],
        },
        None,
    )
}

fn run(c: &mut Core, cmd: &str) -> Vec<String> {
    let n = c.console.lines.len();
    console::apply(c, Op::Insert(cmd.into()));
    console::apply(c, Op::Enter);
    let skip = n.min(c.console.lines.len());
    c.console
        .lines
        .iter()
        .skip(skip + 1)
        .map(|(_, l)| l.clone())
        .collect()
}

/// One frame of the console alone, as in its own window.
fn frame(ctx: &egui::Context, c: &mut Core, events: Vec<Event>) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            Pos2::ZERO,
            egui::vec2(640.0, 380.0),
        )),
        events,
        focused: true,
        ..Default::default()
    };
    // the console has its own window, and with it the keyboard
    ctx.set_embed_viewports(false);
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            console::body(ui, c);
        });
    });
    out.textures_delta.clear();
    out
}

fn shown(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    fn walk(s: &egui::Shape, a: &mut Vec<(String, egui::Rect)>) {
        match s {
            egui::Shape::Text(t) => a.push((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, a)),
            _ => {}
        }
    }
    let mut a = Vec::new();
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut a));
    a
}

fn rect_of(out: &egui::FullOutput, text: &str) -> egui::Rect {
    let all = shown(out);
    let found = all.iter().find(|(t, _)| t == text);
    found
        .unwrap_or_else(|| panic!("{text} not shown: {all:?}"))
        .1
}

fn copied(out: &egui::FullOutput) -> Vec<String> {
    out.platform_output
        .commands
        .iter()
        .filter_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn button(pos: Pos2, b: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: b,
        pressed,
        modifiers: Modifiers::default(),
    }
}

fn key(k: Key, m: Modifiers) -> Event {
    Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: m,
    }
}

fn settle(ctx: &egui::Context, c: &mut Core) -> egui::FullOutput {
    for _ in 0..4 {
        frame(ctx, c, Vec::new());
    }
    frame(ctx, c, Vec::new())
}

#[test]
fn input_selection_replaces_copies_and_cuts() {
    let mut c = core();
    console::apply(&mut c, Op::Insert("puts hello".into()));
    for _ in 0..5 {
        console::apply(&mut c, Op::Select(Box::new(Op::Left)));
    }
    assert_eq!(c.console.selected_text().as_deref(), Some("hello"));
    console::apply(&mut c, Op::Insert("bye".into()));
    assert_eq!(c.console.input, "puts bye");
    assert_eq!(c.console.selected_text(), None);
    console::apply(&mut c, Op::Select(Box::new(Op::Home)));
    assert_eq!(c.console.cut().as_deref(), Some("puts bye"));
    assert_eq!(c.console.input, "");
    // moving without Shift drops the selection
    console::apply(&mut c, Op::Insert("ab".into()));
    console::apply(&mut c, Op::Select(Box::new(Op::Left)));
    console::apply(&mut c, Op::Left);
    assert_eq!(c.console.selected_text(), None);
}

#[test]
fn ctrl_c_copies_and_escape_clears() {
    let mut c = core();
    let ctx = egui::Context::default();
    settle(&ctx, &mut c);
    frame(&ctx, &mut c, vec![Event::Text("set a 1".into())]);
    let out = frame(&ctx, &mut c, vec![Event::Copy]);
    assert!(copied(&out).is_empty());
    if !cfg!(target_os = "macos") {
        assert_eq!(c.console.input, "set a 1", "Ctrl+C keeps the line");
    }
    frame(&ctx, &mut c, vec![key(Key::Home, Modifiers::SHIFT)]);
    let out = frame(&ctx, &mut c, vec![Event::Copy]);
    assert_eq!(copied(&out), ["set a 1"]);
    let out = frame(&ctx, &mut c, vec![Event::Cut]);
    assert_eq!(copied(&out), ["set a 1"]);
    assert_eq!(c.console.input, "");
    frame(&ctx, &mut c, vec![Event::Paste("set b 2".into())]);
    frame(&ctx, &mut c, vec![key(Key::Escape, Modifiers::default())]);
    assert_eq!(c.console.input, "");
}

#[test]
fn the_mouse_selects_on_the_input_line() {
    let mut c = core();
    let ctx = egui::Context::default();
    settle(&ctx, &mut c);
    console::apply(&mut c, Op::Insert("abcdefgh".into()));
    let r = rect_of(&settle(&ctx, &mut c), "% abcdefgh");
    let from = Pos2::new(r.left() + r.width() * 0.2, r.center().y);
    let to = Pos2::new(r.right() + 30.0, r.center().y);
    frame(&ctx, &mut c, vec![Event::PointerMoved(from)]);
    frame(
        &ctx,
        &mut c,
        vec![button(from, PointerButton::Primary, true)],
    );
    for k in 1..=4 {
        let p = from + (to - from) * (k as f32 / 4.0);
        frame(&ctx, &mut c, vec![Event::PointerMoved(p)]);
    }
    frame(
        &ctx,
        &mut c,
        vec![button(to, PointerButton::Primary, false)],
    );
    let out = frame(&ctx, &mut c, vec![Event::Copy]);
    assert_eq!(copied(&out), ["abcdefgh"]);
}

#[test]
fn the_right_click_menu() {
    let mut c = core();
    let ctx = egui::Context::default();
    c.console.output("some-output");
    let p = rect_of(&settle(&ctx, &mut c), "some-output").center();
    frame(&ctx, &mut c, vec![Event::PointerMoved(p)]);
    frame(
        &ctx,
        &mut c,
        vec![button(p, PointerButton::Secondary, true)],
    );
    frame(
        &ctx,
        &mut c,
        vec![button(p, PointerButton::Secondary, false)],
    );
    let out = settle(&ctx, &mut c);
    let texts: Vec<String> = shown(&out).into_iter().map(|(t, _)| t).collect();
    for item in [
        "Cut",
        "Copy",
        "Paste",
        "Find…",
        "Copy All",
        "Save Output…",
        "Load Script…",
        "Clear",
    ] {
        assert!(texts.iter().any(|t| t == item), "{item}: {texts:?}");
    }
}

#[test]
fn typing_never_blanks_the_output() {
    let mut c = core();
    let ctx = egui::Context::default();
    for k in 0..6 {
        c.console.output(&format!("row{k}"));
    }
    settle(&ctx, &mut c);
    let out = frame(&ctx, &mut c, vec![Event::Text("x".into())]);
    rect_of(&out, "row5");
    let out = frame(&ctx, &mut c, vec![Event::Text("y".into())]);
    rect_of(&out, "row5");
}

#[test]
fn history_is_saved_to_a_file() {
    let dir = std::env::temp_dir().join(format!("rxc history {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log.txt");
    let cmds = dir.join("run.tcl");
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
    let mut c = core();
    run(&mut c, "set a 5");
    // as the system writes the path, with a space in it
    let save = format!("history save \"{}\"", log.display());
    let out = run(&mut c, &save);
    assert!(out.iter().any(|l| l.starts_with("Saved ")), "{out:?}");
    assert!(read(&log).contains("% set a 5\n5\n"), "{}", read(&log));
    // a file that exists stays, unless forced
    std::fs::write(&log, "mine").unwrap();
    let out = run(&mut c, &save);
    assert!(out.iter().any(|l| l.contains("-force")), "{out:?}");
    assert_eq!(read(&log), "mine");
    run(&mut c, &save.replace("save", "save -force"));
    assert!(read(&log).contains("% set a 5"));
    // only the commands, also from a script
    let name = cmds.display().to_string().replace('\\', "/");
    run(
        &mut c,
        &format!("if 1 {{history save -commands {{{name}}}}}"),
    );
    assert!(read(&cmds).starts_with("set a 5\n"), "{}", read(&cmds));
    assert!(!read(&cmds).contains("% "));
    for bad in ["history save", "history save -x f", "history keep"] {
        let out = run(&mut c, bad);
        assert!(out.iter().any(|l| l.contains("usage: history")), "{out:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_words() {
    let mut c = core();
    assert_eq!(run(&mut c, "expr {1+1}"), ["2"]);
    assert_eq!(run(&mut c, "!!"), ["2"]);
    let h = run(&mut c, "history");
    assert!(h.iter().any(|l| l.ends_with("expr {1+1}")), "{h:?}");
    run(&mut c, "clear");
    assert!(c.console.lines.is_empty(), "{:?}", c.console.lines);
    let mut c = core();
    let r = run(&mut c, "!!");
    assert!(r.iter().any(|l| l.contains("no previous command")), "{r:?}");
}

#[test]
fn braces_and_quotes_match() {
    let s = "set a [list {x y} \"q\"]";
    assert_eq!(console::matching(s, s.len()), Some((6, 21)));
    assert_eq!(console::matching(s, 17), Some((12, 16)));
    assert_eq!(console::matching(s, 21), Some((18, 20)));
    assert_eq!(console::matching("a \\} b", 4), None);
    assert_eq!(console::matching("{", 1), None);
}

#[test]
fn find_goes_from_the_newest_line_back() {
    let mut c = core();
    for l in ["alpha one", "beta", "Alpha two"] {
        c.console.output(l);
    }
    let lines = &c.console.lines;
    let at = |i: usize| lines.get(i).map(|(_, l)| l.as_str());
    let first = console::find_line(lines, "alpha", None, true).and_then(at);
    assert_eq!(first, Some("Alpha two"));
    let i = console::find_line(lines, "alpha", None, true);
    let next = console::find_line(lines, "alpha", i, true).and_then(at);
    assert_eq!(next, Some("alpha one"));
    assert_eq!(console::find_line(lines, "gamma", None, true), None);
    assert!(matches!(lines.first(), Some((LineKind::Output, _))));
}

#[test]
fn exit_asks_before_losing_work() {
    for word in ["exit", "exit 0", "quit"] {
        let mut c = core();
        run(&mut c, "polygon make box {0 0} {64 64}");
        run(&mut c, word);
        assert!(!c.quit, "{word}");
        assert!(
            matches!(c.dialogs.last(), Some(Dialog::Unsaved(_))),
            "{word}"
        );
    }
    let mut c = core();
    run(&mut c, "exit");
    assert!(c.quit, "nothing to lose");
}

#[test]
fn a_runaway_command_stops_and_stdin_is_not_read() {
    let mut c = core();
    let r = run(&mut c, "while 1 {}");
    assert!(!r.is_empty(), "{r:?}");
    assert_eq!(run(&mut c, "expr 1"), ["1"]);
    let r = run(&mut c, "gets stdin");
    assert!(r.iter().any(|l| l.contains("stdin")), "{r:?}");
}

#[test]
fn the_first_command_shows_only_its_result() {
    let mut c = core();
    assert_eq!(run(&mut c, "expr {6*7}"), ["42"]);
}

fn click(ctx: &egui::Context, c: &mut Core, p: Pos2, b: PointerButton) {
    frame(ctx, c, vec![Event::PointerMoved(p)]);
    frame(ctx, c, vec![button(p, b, true)]);
    frame(ctx, c, vec![button(p, b, false)]);
}

#[test]
fn the_menu_copies_selected_output() {
    let mut c = core();
    let ctx = egui::Context::default();
    c.console.output("copy-this-output-line");
    let r = rect_of(&settle(&ctx, &mut c), "copy-this-output-line");
    let from = Pos2::new(r.left() + 1.0, r.center().y);
    let to = Pos2::new(r.right() - 20.0, r.center().y);
    frame(&ctx, &mut c, vec![Event::PointerMoved(from)]);
    frame(
        &ctx,
        &mut c,
        vec![button(from, PointerButton::Primary, true)],
    );
    for k in 1..=4 {
        let p = from + (to - from) * (k as f32 / 4.0);
        frame(&ctx, &mut c, vec![Event::PointerMoved(p)]);
    }
    frame(
        &ctx,
        &mut c,
        vec![button(to, PointerButton::Primary, false)],
    );
    settle(&ctx, &mut c);
    click(&ctx, &mut c, to, PointerButton::Secondary);
    let item = rect_of(&settle(&ctx, &mut c), "Copy").center();
    frame(&ctx, &mut c, vec![Event::PointerMoved(item)]);
    let mut got = Vec::new();
    for pressed in [true, false] {
        let out = frame(
            &ctx,
            &mut c,
            vec![button(item, PointerButton::Primary, pressed)],
        );
        got.extend(copied(&out));
    }
    assert!(
        got.first().is_some_and(|t| t.starts_with("copy-this")),
        "{got:?}"
    );
}

#[test]
fn find_has_its_own_field() {
    let mut c = core();
    let ctx = egui::Context::default();
    c.console.output("needle here");
    c.console.output("hay");
    console::apply(&mut c, Op::Insert("typed".into()));
    settle(&ctx, &mut c);
    let ctrl_shift = Modifiers {
        ctrl: true,
        command: true,
        shift: true,
        ..Modifiers::default()
    };
    frame(&ctx, &mut c, vec![key(Key::F, ctrl_shift)]);
    settle(&ctx, &mut c);
    frame(&ctx, &mut c, vec![Event::Text("needle".into())]);
    settle(&ctx, &mut c);
    assert_eq!(c.console.input, "typed");
    let find = c.console.find.clone().unwrap_or_default();
    assert_eq!(find.query, "needle");
    let line = find.hit.and_then(|i| c.console.lines.get(i));
    assert_eq!(line.map(|(_, l)| l.as_str()), Some("needle here"));
    frame(&ctx, &mut c, vec![key(Key::Escape, Modifiers::default())]);
    settle(&ctx, &mut c);
    assert!(c.console.find.is_none());
    frame(&ctx, &mut c, vec![Event::Text("!".into())]);
    assert_eq!(
        c.console.input, "typed!",
        "the input line has the keyboard again"
    );
}

#[test]
fn the_system_clipboard_is_built_in() {
    // without it egui keeps a clipboard of its own in each window: nothing typed with
    // Ctrl+C reaches other programs, and Ctrl+V does not see what they copied
    let manifest = include_str!("../../../Cargo.toml");
    let eframe = manifest.lines().find(|l| l.starts_with("eframe = "));
    assert!(
        eframe.is_some_and(|l| l.contains("\"clipboard\"")),
        "{eframe:?}"
    );
}
