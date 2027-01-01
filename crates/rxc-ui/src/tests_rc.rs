// SPDX-License-Identifier: MIT
//! The startup file `.rxcircuitrc` and the toolbar's side.

use crate::core::Core;
use crate::{keyfile, rcfile};
use rxc_engine::Env;
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rxc-rc-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A window started as `run` does: the startup file, then the key-binding file.
fn start(d: &Path, rc: Option<&str>) -> Core {
    let path = d.join(rcfile::FILE_NAME);
    if let Some(text) = rc {
        std::fs::write(&path, text).unwrap();
    }
    let lib = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/lib");
    let mut c = Core::new(
        Env {
            lib_dirs: vec![lib],
        },
        None,
    );
    c.keyfile = Some(d.join(keyfile::FILE_NAME));
    c.rcfile = Some(path);
    c.start_up(true, None);
    c
}

fn rc_text(d: &Path) -> String {
    std::fs::read_to_string(d.join(rcfile::FILE_NAME)).unwrap()
}

fn has_key(c: &Core, function: &str, key: &str) -> bool {
    c.function_keys(function).iter().any(|k| k == key)
}

#[test]
fn a_missing_startup_file_is_created_with_the_key_file_commented_out() {
    let d = dir("new");
    let c = start(&d, None);
    let text = rc_text(&d);
    assert!(text.contains("\n# keybindings "), "{text}");
    assert!(text.contains("\ntoolbar right\n"), "{text}");
    assert!(c.show_toolbar && !c.toolbar_left);
    assert_eq!(c.keyfile, Some(d.join(keyfile::FILE_NAME)));
    assert!(c.rc_errors.is_empty(), "{:?}", c.rc_errors);
}

#[test]
fn an_existing_startup_file_is_read_and_left_as_it_is() {
    let d = dir("keep");
    let text = "# mine\ntoolbar left\n";
    let c = start(&d, Some(text));
    assert!(c.show_toolbar && c.toolbar_left);
    assert_eq!(rc_text(&d), text);
}

#[test]
fn keybindings_names_another_key_file() {
    let d = dir("other");
    std::fs::write(d.join("work.tcl"), "bindkey F6 {Zoom Out}\n").unwrap();
    std::fs::write(d.join(keyfile::FILE_NAME), "bindkey F7 {Zoom Out}\n").unwrap();
    // a relative path is relative to the startup file's folder
    let c = start(&d, Some("keybindings work.tcl\n"));
    assert_eq!(c.keyfile, Some(d.join("work.tcl")));
    assert!(has_key(&c, "Zoom Out", "F6"));
    assert!(!has_key(&c, "Zoom Out", "F7"));
}

#[test]
fn startup_bindings_stay_under_the_key_file() {
    let d = dir("under");
    std::fs::write(d.join(keyfile::FILE_NAME), "bindkey F5 {Zoom In} forget\n").unwrap();
    let mut c = start(&d, Some("bindkey F5 {Zoom In}\nbindkey F6 {Zoom Out}\n"));
    // the key file is read last, so it wins
    assert!(!has_key(&c, "Zoom In", "F5"));
    assert!(has_key(&c, "Zoom Out", "F6"));
    c.load_keyfile();
    assert!(has_key(&c, "Zoom Out", "F6"));
    c.reset_all_keys().unwrap();
    assert!(has_key(&c, "Zoom Out", "F6"));
    // the startup file's bindings are not copied into the key file
    let keys = std::fs::read_to_string(d.join(keyfile::FILE_NAME)).unwrap();
    assert!(!keys.contains("F6"), "{keys}");
}

#[test]
fn a_bad_line_is_reported_and_the_rest_still_runs() {
    let d = dir("bad");
    let c = start(&d, Some("nonsense here\ntoolbar left\ntoolbar hidden\n"));
    assert!(c.toolbar_left && c.show_toolbar);
    assert_eq!(c.rc_errors.len(), 2, "{:?}", c.rc_errors);
    assert!(c.rc_errors[0].starts_with("line 1:"), "{:?}", c.rc_errors);
    assert!(
        c.rc_errors[1].contains("left or right"),
        "{:?}",
        c.rc_errors
    );
    assert!(c.status.contains(".rxcircuitrc"), "{}", c.status);
}

#[test]
fn the_toolbar_menu_writes_only_the_toolbar_line() {
    let d = dir("menu");
    let mut c = start(&d, Some("# mine\ntoolbar right\nbindkey F5 {Zoom In}\n"));
    c.run_menu("Options > Toolbar > Left Side").unwrap();
    assert!(c.show_toolbar && c.toolbar_left);
    let left = "# mine\ntoolbar left\nbindkey F5 {Zoom In}\n";
    assert_eq!(rc_text(&d), left);
    // hiding is not saved, and the side comes back
    c.run_menu("Options > Toolbar > Hidden").unwrap();
    assert!(!c.show_toolbar);
    assert_eq!(rc_text(&d), left);
    c.run_menu("Options > Toolbar > Hidden").unwrap();
    assert!(c.show_toolbar && c.toolbar_left);
    c.run_menu("Options > Toolbar > Right Side").unwrap();
    assert!(rc_text(&d).contains("\ntoolbar right\n"));
    // the earlier names still show and hide
    for old in [
        "Options > Show/Hide Toolbar",
        "Options > Show Toolbar",
        "Options > Disable Toolbar",
    ] {
        let was = c.show_toolbar;
        c.run_menu(old).unwrap();
        assert_eq!(c.show_toolbar, !was, "{old}");
    }
}

#[test]
fn the_undo_steps_are_set_in_the_file_and_in_the_options_menu() {
    let d = dir("undo");
    let c = start(&d, None);
    assert_eq!(c.script.engine.borrow().undo_limit(), 10);
    assert!(rc_text(&d).contains("\nundo limit 10\n"));
    let mut c = start(&d, Some("# mine\nundo limit 20\ntoolbar left\n"));
    assert_eq!(c.eval("undo limit").as_deref(), Ok("20"));
    c.run_menu("Options > Undo Steps...").unwrap();
    let Some(crate::dialogs::Dialog::Prompt(p)) = c.dialogs.last().cloned() else {
        panic!("no prompt")
    };
    assert_eq!(p.value, "20");
    c.eval(&crate::dialogs::fill(&p.cmd, "30")).unwrap();
    assert_eq!(c.script.engine.borrow().undo_limit(), 30);
    assert_eq!(rc_text(&d), "# mine\nundo limit 30\ntoolbar left\n");
    // not a number from 1 to 30: told, and nothing changes
    for bad in ["0", "31", "-1", "2.5", "many", ""] {
        let e = c.eval(&crate::dialogs::fill(&p.cmd, bad)).unwrap_err();
        assert!(e.contains("1 to 30"), "{bad}: {e}");
    }
    assert!(rc_text(&d).contains("undo limit 30\n"));
    // typed in the console it is for this window only
    c.eval("undo limit 5").unwrap();
    assert_eq!(c.script.engine.borrow().undo_limit(), 5);
    assert!(rc_text(&d).contains("undo limit 30\n"));
    let c = start(&d, Some("undo limit 99\n"));
    assert!(c.rc_errors[0].contains("1 to 30"), "{:?}", c.rc_errors);
    assert_eq!(c.script.engine.borrow().undo_limit(), 10);
}

#[test]
fn a_toolbar_line_is_added_when_there_is_none() {
    assert_eq!(
        rcfile::with_toolbar("# mine", true),
        "# mine\ntoolbar left\n"
    );
    assert_eq!(rcfile::with_toolbar("", false), "toolbar right\n");
    // comments are not the setting
    assert_eq!(
        rcfile::with_toolbar("# toolbar left\n", false),
        "# toolbar left\ntoolbar right\n"
    );
}

#[test]
fn settings_apply_on_every_page() {
    let d = dir("pages");
    let mut c = start(
        &d,
        Some("config grid spacing 64\nconfig coordstyle centimeters\nconfig colorscheme inverse\n"),
    );
    assert!(c.rc_errors.is_empty(), "{:?}", c.rc_errors);
    assert!(c.script.engine.borrow().settings.invert);
    let first = c.info().grid;
    assert!(first.contains(" cm"), "{first}");
    c.eval("xcircuit::page goto 2").unwrap();
    assert_eq!(c.info().grid, first);
}

#[test]
fn a_startup_error_is_still_shown_after_the_drawing_opens() {
    let d = dir("open");
    let drawing = d.join("a.ps");
    let drawing = drawing.to_str().unwrap().replace('\\', "/");
    let mut c = start(&d, Some("nonsense\n"));
    c.eval(&format!("xcircuit::page save {{{drawing}}}"))
        .unwrap();
    c.start_up(true, Some(&drawing));
    assert!(c.status.contains(".rxcircuitrc"), "{}", c.status);
}
