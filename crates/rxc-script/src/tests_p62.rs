// SPDX-License-Identifier: MIT
//! Unit tests of the P6-2 commands: netlist queries, instance handles, library pages,
//! hierarchical handles, graphic make, page/library import, label insert, page save.

#![allow(clippy::unwrap_used, clippy::panic)]

use crate::Script;
use rxc_engine::Engine;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A script with the fixture `case_hier.ps` loaded on page 1.
fn script() -> Script {
    let env = rxc_engine::Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    let mut s = Script::new(Engine::new(env));
    let f = root().join("reference/corpus/cases/case_hier.ps");
    s.interp
        .set_var("::root", &root().to_string_lossy())
        .unwrap();
    s.eval(&format!("xcircuit::page load {{{}}}", f.display()))
        .unwrap();
    s
}

fn ok(s: &mut Script, cmd: &str) -> String {
    match s.eval(cmd) {
        Ok(r) => r,
        Err(e) => panic!("{cmd}: {}", e.message()),
    }
}

fn fail(s: &mut Script, cmd: &str) -> String {
    match s.eval(cmd) {
        Ok(r) => panic!("{cmd}: expected an error, got {r:?}"),
        Err(e) => e.message(),
    }
}

/// The string parts of the label with handle `h` (`TclGetStringParts`).
fn label_parts(s: &mut Script, h: &str) -> String {
    let hd = crate::args::parse_handle(h).unwrap();
    let mut e = s.engine.borrow_mut();
    let (o, i) = e.find_handle(hd).unwrap();
    let doc = &e.doc;
    match doc.obj(o).and_then(|x| x.parts.get(i)).map(|x| &x.kind) {
        Some(rxc_model::Kind::Label(l)) => crate::args::string_parts(&l.string, doc),
        _ => String::new(),
    }
}

/// A scratch directory for files written by a test.
fn scratch(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!("rxc-script-p62-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn netlist_make_and_repeat() {
    let mut s = script();
    let a = ok(&mut s, "xcircuit::netlist make");
    assert!(a.starts_with(
        "globals {{{Font Times-Roman} {Text Vdd}} -1 {{Font Times-Roman} {Text GND}} -2} circuit {{name analog::nmos handle H"
    ));
    assert!(a.contains("{name inv handle H"));
    assert!(a.contains(
        "calls {{name analog::nmos ports {3 4 2 -2 1 3}} {name analog::pmos ports {3 3 2 4 1 -1}}}"
    ));
    // the netlister state persists: the same netlist (and handles) again
    assert_eq!(ok(&mut s, "xcircuit::netlist make"), a);
    // the top instance handle is the page handle
    let ph = ok(&mut s, "xcircuit::page handle");
    assert!(a.contains(&format!("{{name inv handle {ph} ")));
    // element handles stay valid across netlist commands (temporary pins are added at
    // the end of the parts)
    let h = ok(&mut s, "lindex [xcircuit::object parts] 0");
    ok(
        &mut s,
        "xcircuit::netlist write spice probe-unused -flat; file delete inv.probe-unused",
    );
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {h} type")),
        "Object Instance"
    );
}

#[test]
fn netlist_names_positions_and_selection() {
    let mut s = script();
    assert_eq!(ok(&mut s, "xcircuit::netlist get in"), "in");
    assert_eq!(ok(&mut s, "xcircuit::netlist get out -hier"), "out");
    assert_eq!(ok(&mut s, "xcircuit::netlist get {0 0}"), "out");
    assert_eq!(ok(&mut s, "xcircuit::netlist get {9999 9999} -quiet"), "");
    assert_eq!(fail(&mut s, "xcircuit::netlist get {9999 9999}"), "");
    assert_eq!(
        fail(&mut s, "xcircuit::netlist get nosuchpin"),
        "Cannot find position for pin nosuchpin"
    );
    assert_eq!(ok(&mut s, "xcircuit::netlist position in"), "-64 0");
    assert_eq!(ok(&mut s, "xcircuit::netlist highlight out"), "4");
    assert_eq!(
        ok(&mut s, "xcircuit::netlist highlight nosuch"),
        "No such network nosuch"
    );
    let sel = ok(&mut s, "xcircuit::netlist select out");
    assert_eq!(sel.split(' ').count(), 4);
    assert_eq!(ok(&mut s, "xcircuit::select"), "4");
    // a selected wire names its net
    ok(&mut s, "xcircuit::deselect");
    assert_eq!(
        ok(
            &mut s,
            "xcircuit::select [lindex [xcircuit::object parts] 4]; xcircuit::netlist get"
        ),
        "in"
    );
    // no selection: -hier gives the (empty) hierarchy of the top page
    ok(&mut s, "xcircuit::deselect");
    assert_eq!(ok(&mut s, "xcircuit::netlist get -hier"), "");
    assert_eq!(fail(&mut s, "xcircuit::netlist get"), "");
    assert_eq!(ok(&mut s, "xcircuit::netlist parse spice"), "");
    assert_eq!(
        fail(&mut s, "xcircuit::netlist get -up"),
        "",
        "\"up\" on the top page is an error (message printed)"
    );
}

#[test]
fn netlist_goto_connect_update_autonumber() {
    let mut s = script();
    ok(
        &mut s,
        "xcircuit::netlist write spice probe-goto; file delete inv.probe-goto",
    );
    ok(&mut s, "xcircuit::netlist goto M1");
    assert_eq!(ok(&mut s, "xcircuit::object name"), "analog::nmos");
    ok(&mut s, "xcircuit::page 1 goto");
    ok(&mut s, "xcircuit::netlist goto analog::nmos(1)");
    assert_eq!(ok(&mut s, "xcircuit::object name"), "analog::nmos");
    ok(&mut s, "xcircuit::page 1 goto");
    assert_eq!(
        fail(&mut s, "xcircuit::netlist goto nosuch"),
        "Not a valid network."
    );
    ok(&mut s, "xcircuit::netlist update");
    ok(&mut s, "xcircuit::netlist autonumber");
    ok(&mut s, "xcircuit::netlist autonumber -forget");
    assert_eq!(
        fail(&mut s, "xcircuit::netlist connect 99"),
        "Bad page number for master schematic"
    );
    assert_eq!(
        fail(&mut s, "xcircuit::netlist unconnect"),
        "Page is not a secondary schematic"
    );
    assert_eq!(
        fail(&mut s, "xcircuit::netlist connect 1"),
        "Attempt to specify schematic as its own master"
    );
    // page 2 becomes a secondary schematic of page 1, then independent again
    ok(&mut s, "xcircuit::page make second");
    ok(&mut s, "xcircuit::label make pin {{Text a}} {0 0}");
    ok(&mut s, "xcircuit::netlist connect 1");
    assert_eq!(ok(&mut s, "xcircuit::schematic type"), "secondary");
    ok(&mut s, "xcircuit::netlist unconnect");
    assert_eq!(ok(&mut s, "xcircuit::schematic type"), "primary");
    assert_eq!(
        fail(&mut s, "xcircuit::netlist write"),
        "wrong # args: should be \"xcircuit::netlist write format [extension] [spice_end] [-option]\""
    );
}

#[test]
fn netlist_spice_end_option() {
    let mut s = script();
    let d = scratch("spiceend");
    let base = d.join("x").to_string_lossy().into_owned();
    ok(&mut s, &format!("cd {{{}}}", d.display()));
    ok(&mut s, "xcircuit::netlist write spice sp false");
    let t = std::fs::read_to_string(d.join("inv.sp")).unwrap();
    assert!(!t.contains(".end"), "{t}");
    ok(&mut s, "xcircuit::netlist write spice sp");
    let t = std::fs::read_to_string(d.join("inv.sp")).unwrap();
    assert!(t.ends_with(".end\n"), "{t}");
    let _ = base;
}

#[test]
fn netlist_ratsnest_replaces_wires() {
    let mut s = script();
    let before = ok(&mut s, "llength [xcircuit::object parts]");
    ok(&mut s, "xcircuit::netlist ratsnest");
    let types = ok(
        &mut s,
        "set l {}; foreach h [xcircuit::object parts] {lappend l [xcircuit::element $h type]}; set l",
    );
    assert_ne!(before, ok(&mut s, "llength [xcircuit::object parts]"));
    assert!(types.contains("Polygon"), "{types}");
    // undoable as one step
    ok(&mut s, "xcircuit::undo");
    assert_eq!(ok(&mut s, "llength [xcircuit::object parts]"), before);
}

#[test]
fn instance_handles_of_pages_and_libraries() {
    let mut s = script();
    let ph = ok(&mut s, "xcircuit::page handle");
    assert!(ph.starts_with('H'));
    assert_eq!(ok(&mut s, "xcircuit::page 1 handle"), ph);
    assert_eq!(ok(&mut s, "xcircuit::object handle"), ph);
    assert_eq!(ok(&mut s, &format!("xcircuit::object {ph} name")), "inv");
    let nh = ok(&mut s, "xcircuit::object handle analog::nmos");
    assert_eq!(
        ok(&mut s, &format!("xcircuit::object {nh} name")),
        "analog::nmos"
    );
    assert_eq!(ok(&mut s, &format!("xcircuit::object {nh} handle")), nh);
    assert_eq!(
        fail(&mut s, "xcircuit::object handle nosuchobject"),
        "Object is not loaded."
    );
    let l2 = ok(&mut s, "xcircuit::library 2 handle");
    assert!(l2.split(' ').count() > 5);
    assert_eq!(
        ok(&mut s, "xcircuit::library 2 handle"),
        l2,
        "stable handles"
    );
    // NameToObject gives the library instance listed by "library <n> handle"
    let r = s.engine.borrow().name_to_inst("analog::nmos", false);
    let Some(rxc_engine::InstRef::Lib { lib, .. }) = r else {
        panic!("{r:?}")
    };
    let n = lib + 1;
    let lh = ok(&mut s, &format!("xcircuit::library {n} handle"));
    assert!(lh.split(' ').any(|h| h == nh), "{lh}");
    assert_eq!(
        ok(
            &mut s,
            &format!("llength [xcircuit::library {n} handle analog::nmos]")
        ),
        "1"
    );
    assert_eq!(
        ok(
            &mut s,
            &format!("llength [xcircuit::library {n} handle nmos]")
        ),
        "0"
    );
}

/// synopsys.tcl (`read_synopsys`): on the library page, the library instance handles
/// are elements (`element $h type`, `instance $h bbox recompute`).
#[test]
fn library_page_handles_are_elements() {
    let mut s = script();
    let r = ok(
        &mut s,
        "xcircuit::library \"User Library\" goto
         set liblist [xcircuit::library \"User Library\" handle]
         set t {}
         foreach handle $liblist {
            if {[xcircuit::element $handle type] == \"Object Instance\"} {
               xcircuit::instance $handle bbox recompute
               lappend t ok
            }
         }
         list [llength $liblist] [llength $t]",
    );
    let n: Vec<&str> = r.split(' ').collect();
    assert_eq!(n.first(), n.get(1), "{r}");
    assert_ne!(n.first(), Some(&"0"));
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "catalog");
    // library 2: instance and name label per (visible) object
    ok(&mut s, "xcircuit::library 2 goto");
    let parts = ok(&mut s, "lrange [xcircuit::object parts] 0 1");
    let h = ok(&mut s, "lindex [xcircuit::library 2 handle] 0");
    assert_eq!(parts.split(' ').next(), Some(h.as_str()));
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {h} type")),
        "Object Instance"
    );
    let lab = parts.split(' ').nth(1).unwrap_or("").to_string();
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {lab} type")),
        "Label"
    );
    // back on a drawing page, the library instances are no elements of it
    ok(&mut s, "xcircuit::deselect; xcircuit::page 1 goto");
    assert_eq!(ok(&mut s, "xcircuit::object name"), "inv");
    assert_eq!(
        fail(&mut s, &format!("xcircuit::element {h} type")),
        "No such element exists."
    );
}

#[test]
fn hierarchical_handles() {
    let mut s = script();
    // instance of analog::nmos on the page and the first element inside it
    let inst = ok(
        &mut s,
        "foreach h [xcircuit::object parts] {if {[xcircuit::element $h type] == \"Object Instance\" && [xcircuit::object $h name] == \"analog::nmos\"} {set r $h; break}}; set r",
    );
    ok(&mut s, "xcircuit::deselect");
    let inner = ok(
        &mut s,
        &format!("lindex [lindex [xcircuit::object {inst} parts] 0] 0"),
    );
    let _ = inner;
    // the parts of the object: find a polygon inside nmos
    let poly = ok(
        &mut s,
        &format!(
            "xcircuit::deselect; xcircuit::push {inst}; set r {{}}; foreach h [xcircuit::object parts] {{if {{[xcircuit::element $h type] == \"Polygon\"}} {{set r $h; break}}}}; xcircuit::pop; set r"
        ),
    );
    assert!(poly.starts_with('H'), "{poly}");
    ok(&mut s, "xcircuit::deselect");
    let hh = format!("{inst}/{poly}");
    let top_el = ok(&mut s, "lindex [xcircuit::object parts] 0");
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {hh} type")),
        "Polygon"
    );
    assert_eq!(ok(&mut s, "xcircuit::select"), "1");
    // a plain handle while the selection is hierarchical: different objects
    // (the handle fails to convert, so it is taken as an option word, as in C)
    let m = fail(&mut s, &format!("xcircuit::element {top_el} type"));
    assert!(m.starts_with("bad option"), "{m}");
    assert_eq!(
        crate::args::parse_handle_hier(&mut s.engine.borrow_mut(), &top_el),
        Err("Attempt to select components in different objects.".into())
    );
    ok(&mut s, "xcircuit::deselect");
    // conversion errors show for handle lists (a single word that is no handle is taken
    // as an option, as in C)
    assert_eq!(
        fail(
            &mut s,
            &format!("xcircuit::element {{{poly}/{poly} {poly}}} type")
        ),
        "Bad component in hierarchical element handle."
    );
    let wire = ok(&mut s, "lindex [xcircuit::object parts] 4");
    assert_eq!(
        fail(
            &mut s,
            &format!("xcircuit::element {{{wire}/{poly} {wire}}} type")
        ),
        "Hierarchical element handle component is not an object instance."
    );
    assert_eq!(
        fail(
            &mut s,
            &format!("xcircuit::element {{{inst}/Hzz {wire}}} type")
        ),
        format!("expected handle but got \"{inst}/Hzz\"")
    );
}

#[test]
fn graphic_make_ppm_and_gradient() {
    let mut s = script();
    let d = scratch("ppm");
    let f = d.join("img.ppm");
    let mut data = b"P6\n# test\n2 2\n255\n".to_vec();
    data.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]);
    std::fs::write(&f, data).unwrap();
    let h = ok(
        &mut s,
        &format!("xcircuit::graphic make {{{}}} {{10 20}} 2.0", f.display()),
    );
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {h} type")),
        "Graphic"
    );
    assert_eq!(ok(&mut s, &format!("xcircuit::graphic {h} scale")), "2.0");
    assert_eq!(
        ok(&mut s, &format!("xcircuit::graphic {h} position")),
        "{10 20}"
    );
    ok(&mut s, "xcircuit::deselect");
    // the image is loaded once
    let h2 = ok(
        &mut s,
        &format!("xcircuit::graphic make {{{}}} {{0 0}} 1.0", f.display()),
    );
    assert_ne!(h, h2);
    {
        let e = s.engine.borrow();
        assert_eq!(e.doc.images.len(), 1);
        assert_eq!(
            e.doc.images.first().map(|i| (i.width, i.height)),
            Some((2, 2))
        );
    }
    ok(&mut s, "xcircuit::deselect");
    let g = ok(&mut s, "xcircuit::graphic make gradient {0 0} 1.0 1 2");
    assert_eq!(
        ok(&mut s, &format!("xcircuit::element {g} type")),
        "Graphic"
    );
    ok(&mut s, "xcircuit::deselect");
    ok(&mut s, "xcircuit::graphic make gradient {0 0} 1.0");
    {
        let e = s.engine.borrow();
        let names: Vec<&str> = e.doc.images.iter().map(|i| i.filename.as_str()).collect();
        assert_eq!(names.get(1..), Some(&["gradient00", "gradient01"][..]));
    }
    ok(&mut s, "xcircuit::deselect");
    // unreadable or non-P6 files fail without a message (as in XCircuit)
    assert_eq!(
        fail(&mut s, "xcircuit::graphic make /nonexistent.ppm {0 0} 1.0"),
        ""
    );
    let bad = d.join("bad.ppm");
    std::fs::write(&bad, b"P3 1 1 255\n0 0 0\n").unwrap();
    assert_eq!(
        fail(
            &mut s,
            &format!("xcircuit::graphic make {{{}}} {{0 0}} 1.0", bad.display())
        ),
        ""
    );
    assert_eq!(
        fail(&mut s, "xcircuit::graphic make x {0 0} 1.0 1"),
        "wrong # args: should be \"xcircuit::graphic option ?arg ...?\""
    );
    // undo removes the graphic
    let n = ok(&mut s, "llength [xcircuit::object parts]");
    ok(
        &mut s,
        "xcircuit::graphic make gradient {0 0} 1.0; xcircuit::deselect; xcircuit::undo",
    );
    assert_eq!(ok(&mut s, "llength [xcircuit::object parts]"), n);
}

#[test]
fn page_import_and_background() {
    let mut s = script();
    let n1 = ok(&mut s, "llength [xcircuit::object parts]");
    ok(&mut s, "xcircuit::page make imported");
    assert_eq!(ok(&mut s, "llength [xcircuit::object parts]"), "0");
    ok(
        &mut s,
        "xcircuit::page import xcircuit [file join $::root reference/corpus/cases/case_hier.ps]",
    );
    assert_eq!(ok(&mut s, "llength [xcircuit::object parts]"), n1);
    // the page keeps its name; no page was added for the file
    assert_eq!(ok(&mut s, "xcircuit::page label"), "imported");
    assert_eq!(
        fail(&mut s, "xcircuit::page import xcircuit"),
        "Must specify a filename to import!"
    );
    assert_eq!(
        fail(&mut s, "xcircuit::page import background"),
        "Must specify one filename for import"
    );
    assert_eq!(
        fail(&mut s, "xcircuit::page import spice x.spc"),
        "ASG not compiled in;  function is unavailable.\n"
    );
    let d = scratch("bg");
    let f = d.join("bg.ps");
    std::fs::write(&f, b"%!PS\n%%BoundingBox: 0 0 72 144\nshowpage\n").unwrap();
    ok(
        &mut s,
        &format!("xcircuit::page import background {{{}}}", f.display()),
    );
    let e = s.engine.borrow();
    let p = e.doc.pages.get(e.doc.page).unwrap();
    assert_eq!(p.background.name.as_deref(), Some(&*f.to_string_lossy()));
    assert!(p.background.bbox.height > p.background.bbox.width);
}

#[test]
fn library_import_one_object() {
    let mut s = script();
    let nlibs = s.engine.borrow().doc.libs.len();
    // without a library: into the user library
    ok(
        &mut s,
        "xcircuit::library import musiclib.lps musiclib::qstem1",
    );
    let e = s.engine.borrow();
    assert_eq!(e.doc.libs.len(), nlibs);
    let lib = e.doc.libs.last().unwrap();
    let names: Vec<&str> = lib.objects.iter().map(|&o| e.doc.name(o)).collect();
    assert!(names.contains(&"musiclib::qstem1"), "{names:?}");
    assert!(
        names.contains(&"musiclib::qn"),
        "dependencies come along: {names:?}"
    );
    assert!(
        names.len() < 6,
        "only the object and what it uses: {names:?}"
    );
    drop(e);
    // a missing object: the file is read but nothing is imported
    ok(&mut s, "xcircuit::library 1 import musiclib.lps nosuchobj");
    assert_eq!(
        fail(&mut s, "xcircuit::library import musiclib.lps"),
        "wrong # args: should be \"xcircuit::library option ?arg ...?\""
    );
}

#[test]
fn label_insert_edits_a_label() {
    let mut s = script();
    assert_eq!(
        fail(&mut s, "xcircuit::label insert text abc"),
        "Must be in edit mode to insert into label."
    );
    // start a label at the cursor ("Text" action = textbutton), then type into it
    ok(&mut s, "xcircuit::action Text");
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "text");
    ok(&mut s, "xcircuit::label insert text ab");
    ok(&mut s, "xcircuit::label insert subscript");
    ok(&mut s, "xcircuit::label insert text c");
    ok(
        &mut s,
        "xcircuit::action {Text Left}; xcircuit::action {Text Left}",
    );
    ok(&mut s, "xcircuit::label insert text X");
    ok(
        &mut s,
        "xcircuit::action {Text End}; xcircuit::action {Text Delete}",
    );
    ok(&mut s, "xcircuit::label insert color 2");
    ok(&mut s, "xcircuit::label insert scale 0.5");
    assert_eq!(
        fail(&mut s, "xcircuit::label insert name NoSuchFont"),
        "Invalid font name."
    );
    assert_eq!(
        fail(&mut s, "xcircuit::label insert"),
        "wrong # args: should be \"xcircuit::label insert insert_type\""
    );
    assert_eq!(
        fail(&mut s, "xcircuit::label insert subscript extra"),
        "wrong # args: should be \"xcircuit::label insert insertion_type ?arg ...?\""
    );
    let h = ok(&mut s, "xcircuit::select get");
    ok(&mut s, "xcircuit::action {Text Return}");
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "normal");
    // "X" goes to the end of the text before the subscript; "Text End" + "Text Delete"
    // removes the "c"
    assert_eq!(
        label_parts(&mut s, &h),
        "{Font Helvetica} {Text abX} Subscript {Color {0 0 0}} {{Font Scale} 0.5}"
    );
    // an empty label is deleted on return
    let n = ok(&mut s, "llength [xcircuit::object parts]");
    ok(
        &mut s,
        "xcircuit::action Text; xcircuit::action {Text Return}",
    );
    assert_eq!(ok(&mut s, "llength [xcircuit::object parts]"), n);
    // a selected label is edited at its end
    ok(
        &mut s,
        &format!("xcircuit::select {h}; xcircuit::action Edit"),
    );
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "etext");
    ok(&mut s, "xcircuit::label insert text !");
    ok(&mut s, "xcircuit::action {Text Return}");
    assert!(
        label_parts(&mut s, &h).ends_with("{Text !}"),
        "{}",
        label_parts(&mut s, &h)
    );
    assert_eq!(
        fail(&mut s, &format!("xcircuit::label {h} insert text a")),
        "Insertion into handle or selection not supported (yet)"
    );
}

#[test]
fn page_save_keeps_the_given_file_name() {
    let mut s = script();
    let d = scratch("save");
    let f = d.join("copy.ps").to_string_lossy().into_owned();
    ok(&mut s, &format!("xcircuit::page save {{{f}}}"));
    let t = std::fs::read_to_string(&f).unwrap();
    assert!(t.lines().nth(1) == Some("%%Title: copy.ps"), "{t:.80}");
    assert_eq!(
        s.engine
            .borrow()
            .doc
            .pages
            .first()
            .and_then(|p| p.filename.clone()),
        Some(f.clone())
    );
    // without a '.', ".ps" is added to the written file only
    let g = d.join("noext").to_string_lossy().into_owned();
    ok(&mut s, &format!("xcircuit::page save {{{g}}}"));
    let t = std::fs::read_to_string(format!("{g}.ps")).unwrap();
    assert!(t.lines().nth(1) == Some("%%Title: noext"));
    // a page without a file name is not saved
    ok(&mut s, "xcircuit::page make fresh");
    ok(&mut s, "xcircuit::page save");
    assert!(!d.join("fresh.ps").exists());
}

#[test]
fn page_load_result_is_the_page_name_residual() {
    let env = rxc_engine::Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    let mut s = Script::new(Engine::new(env));
    let f = root().join("reference/corpus/cases/case_hier.ps");
    // startloadfile ends with newpage(): the page name window message leaves "1"
    assert_eq!(
        ok(&mut s, &format!("xcircuit::page load {{{}}}", f.display())),
        "1"
    );
}

#[test]
fn netlist_highlight_drives_engine_highlights() {
    let mut s = script();
    assert!(s.engine.borrow().highlights.is_empty());
    // by name: the wires and pin labels of "out" in the current object
    assert_eq!(ok(&mut s, "xcircuit::netlist highlight out"), "4");
    let top = s.engine.borrow_mut().top_obj().unwrap();
    let hl = s.engine.borrow().highlights.clone();
    assert!(!hl.is_empty());
    let own = hl
        .iter()
        .find(|h| h.object == top && h.path.is_empty())
        .unwrap();
    assert!(!own.parts.is_empty());
    // the same parts `netlist select` finds
    let sel = ok(&mut s, "xcircuit::netlist select out");
    assert_eq!(sel.split(' ').count(), own.parts.len());
    ok(&mut s, "xcircuit::deselect");
    // unhighlight clears it
    ok(&mut s, "xcircuit::netlist unhighlight");
    assert!(s.engine.borrow().highlights.is_empty());
    // by position: the net under the point, with its name as the result
    assert_eq!(ok(&mut s, "xcircuit::netlist highlight {0 0}"), "out");
    assert!(!s.engine.borrow().highlights.is_empty());
    // nothing there: no highlight
    ok(&mut s, "xcircuit::netlist highlight {9999 9999}");
    assert!(s.engine.borrow().highlights.is_empty());
    // no arguments: the net of the selection (nothing selected: nothing happens)
    assert_eq!(ok(&mut s, "xcircuit::netlist highlight"), "");
    assert!(s.engine.borrow().highlights.is_empty());
    ok(
        &mut s,
        "xcircuit::select [lindex [xcircuit::object parts] 4]",
    );
    assert_eq!(ok(&mut s, "xcircuit::netlist highlight"), "in");
    assert!(!s.engine.borrow().highlights.is_empty());
    // a page change shows the other page's (none); coming back shows it again
    ok(&mut s, "xcircuit::page 2");
    assert!(s.engine.borrow().highlights.is_empty());
    ok(&mut s, "xcircuit::page 1");
    assert!(!s.engine.borrow().highlights.is_empty());
    // a change of the document drops it
    ok(&mut s, "xcircuit::label make normal {hello} {500 500}");
    assert!(s.engine.borrow().highlights.is_empty());
    // clear_highlights
    ok(&mut s, "xcircuit::netlist highlight out");
    s.engine.borrow_mut().clear_highlights();
    assert!(s.engine.borrow().highlights.is_empty());
}

#[test]
fn special_character_chooser_through_label_insert() {
    let mut s = script();
    ok(&mut s, "xcircuit::action Text");
    ok(&mut s, "xcircuit::label insert text a");
    ok(&mut s, "xcircuit::select get");
    // without a code: the chooser opens (the GUI shows the font's characters)
    ok(&mut s, "xcircuit::label insert special");
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "fontcat");
    assert!(s.engine.borrow().special_pending().is_some());
    // the answer inserts the character and returns to the text mode
    ok(&mut s, "xcircuit::label insert special 169");
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "text");
    // 0 closes the chooser without a character
    ok(&mut s, "xcircuit::label insert special");
    ok(&mut s, "xcircuit::label insert special 0");
    assert_eq!(ok(&mut s, "xcircuit::eventmode"), "text");
    ok(&mut s, "xcircuit::action {Text Return}");
    let e = s.engine.borrow();
    let o = e.doc.top().unwrap();
    let l = e
        .doc
        .obj(o)
        .unwrap()
        .parts
        .last()
        .unwrap()
        .as_label()
        .unwrap()
        .clone();
    assert_eq!(
        l.string.last(),
        Some(&rxc_model::StringPart::Text(vec![b'a', 169]))
    );
}

#[test]
fn parameter_make_on_selected_elements() {
    let mut s = script();
    ok(&mut s, "xcircuit::page 4");
    let p = ok(&mut s, "xcircuit::polygon make 2 {0 0} {64 32}");
    // linewidth of the selected wire becomes a parameter of the page object
    ok(&mut s, &format!("xcircuit::select {p}"));
    ok(&mut s, "xcircuit::parameter make linewidth");
    ok(&mut s, "xcircuit::deselect");
    {
        let mut e = s.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let ob = e.doc.obj(o).unwrap();
        let op = ob.params.iter().find(|q| q.key == "p_wid").unwrap();
        assert_eq!(op.which, rxc_model::P_LINEWIDTH);
        assert_eq!(op.value, rxc_model::ParamValue::Float(1.0));
        assert_eq!(ob.parts[0].passed[0].key, "p_wid");
    }
    // x position with a given key: the whole wire, relative to its first point
    ok(&mut s, &format!("xcircuit::select {p}"));
    ok(&mut s, "xcircuit::parameter make {x position} -1 xk");
    {
        let mut e = s.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let ob = e.doc.obj(o).unwrap();
        assert!(ob.params.iter().any(|q| q.key == "p_xps"));
    }
    ok(&mut s, "xcircuit::deselect");
    // a duplicate is refused
    ok(&mut s, &format!("xcircuit::select {p}"));
    ok(&mut s, "xcircuit::parameter make linewidth");
    ok(&mut s, "xcircuit::deselect");
    {
        let mut e = s.engine.borrow_mut();
        let o = e.top_obj().unwrap();
        let n = e
            .doc
            .obj(o)
            .unwrap()
            .params
            .iter()
            .filter(|q| q.which == rxc_model::P_LINEWIDTH)
            .count();
        assert_eq!(n, 1);
    }
    // the text of a selected label becomes a string parameter
    let l = ok(&mut s, "xcircuit::label make normal {{Text hello}} {0 100}");
    ok(&mut s, &format!("xcircuit::select {l}"));
    ok(&mut s, "xcircuit::parameter make substring greeting");
    ok(&mut s, "xcircuit::deselect");
    assert_eq!(
        label_parts(&mut s, &l),
        "{Font Helvetica} {Parameter greeting}"
    );
    assert_eq!(
        ok(&mut s, "xcircuit::parameter get greeting"),
        "{{Text hello} {End Parameter}}"
    );
    // one undo step each
    ok(&mut s, "xcircuit::undo");
    assert!(label_parts(&mut s, &l).contains("{Text hello}"));
}

#[test]
fn page_save_without_file_name_reports_it() {
    let mut s = script();
    ok(&mut s, "xcircuit::page 3");
    ok(&mut s, "xcircuit::page save");
    let e = s.engine.borrow();
    assert!(
        e.doc
            .log
            .iter()
            .any(|m| m == "Error: No filename for schematic."),
        "{:?}",
        e.doc.log
    );
}

#[test]
fn action_runs_the_editing_functions() {
    let mut s = script();
    ok(&mut s, "xcircuit::page 4");
    let a = ok(&mut s, "xcircuit::polygon make 2 {0 0} {64 0}");
    let b = ok(&mut s, "xcircuit::polygon make 2 {0 32} {64 32}");
    ok(
        &mut s,
        &format!("xcircuit::select {a}; xcircuit::select {b}"),
    );
    ok(&mut s, "xcircuit::action Exchange");
    ok(&mut s, "xcircuit::deselect");
    let parts = ok(&mut s, "xcircuit::object parts");
    assert_eq!(parts, format!("{b} {a}"));
    // a function that needs the UI leaves a request for it
    ok(&mut s, "xcircuit::action {Select Save}");
    assert!(s
        .engine
        .borrow()
        .ui_requests
        .iter()
        .any(|r| r.function == "Select Save"));
}

#[test]
fn element_exchange_changes_the_drawing_order() {
    let mut s = script();
    ok(&mut s, "xcircuit::page make; xcircuit::page 2");
    let a = ok(&mut s, "xcircuit::polygon make box {0 0} {64 64}");
    let b = ok(&mut s, "xcircuit::polygon make box {96 0} {160 64}");
    let order = |s: &mut Script| ok(s, "xcircuit::object parts");
    assert!(order(&mut s).ends_with(&format!("{a} {b}")));
    // one element goes to the top
    ok(
        &mut s,
        &format!("xcircuit::select {a}; xcircuit::element exchange; xcircuit::deselect"),
    );
    assert!(
        order(&mut s).ends_with(&format!("{b} {a}")),
        "{}",
        order(&mut s)
    );
}

#[test]
fn element_snap_moves_points_onto_the_grid() {
    let mut s = script();
    ok(&mut s, "xcircuit::page make; xcircuit::page 2");
    let h = ok(&mut s, "xcircuit::polygon make 2 {3 5} {131 133}");
    ok(
        &mut s,
        &format!("xcircuit::select {h}; xcircuit::element snap"),
    );
    assert_eq!(
        ok(&mut s, &format!("xcircuit::polygon {h} points")),
        "{0 0} {128 128}"
    );
}

#[test]
fn saving_a_page_clears_its_unsaved_mark() {
    let mut s = script();
    let f = scratch("changes")
        .join("c.ps")
        .to_string_lossy()
        .into_owned();
    ok(&mut s, "xcircuit::polygon make box {0 0} {64 64}");
    assert_ne!(ok(&mut s, "xcircuit::page changes"), "0");
    ok(&mut s, &format!("xcircuit::page save {{{f}}}"));
    assert_eq!(ok(&mut s, "xcircuit::page changes"), "0");
    // a later change marks it again
    ok(&mut s, "xcircuit::polygon make box {96 0} {160 64}");
    assert_ne!(ok(&mut s, "xcircuit::page changes"), "0");
}
