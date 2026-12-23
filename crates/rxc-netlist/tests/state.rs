// SPDX-License-Identifier: MIT
//! Netlister state: a new netlister on a document that already had a netlist made
//! regenerates it (the validity of a netlist belongs to the netlister, not to the
//! document), and the Tcl-list netlist (`netlist make`) of the fixture.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::Doc;
use rxc_netlist::state::InstRef;
use rxc_netlist::{Format, NVal, Netlister};
use std::path::PathBuf;

fn fixture() -> Doc {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let env = Env {
        lib_dirs: vec![root.join("runtime/lib")],
    };
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, &env);
    let f = root.join("reference/corpus/cases/case_hier.ps");
    let mut ev = NoEval;
    if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut ev, &f.to_string_lossy()) {
        panic!("{e}");
    }
    doc
}

#[test]
fn a_new_netlister_regenerates() {
    let mut doc = fixture();
    let mut ev = NoEval;
    let a = Netlister::new().write(&mut doc, &mut ev, 0, Format::Spice);
    let b = Netlister::new().write(&mut doc, &mut ev, 0, Format::Spice);
    assert!(a.is_ok(), "{a:?}");
    assert_eq!(a, b);
    // and the same netlister reuses its netlist
    let mut n = Netlister::new();
    let c = n.write(&mut doc, &mut ev, 0, Format::Spice);
    let d = n.write(&mut doc, &mut ev, 0, Format::Spice);
    assert_eq!(c, a);
    assert_eq!(d, a);
}

#[test]
fn tcl_list_netlist() {
    let mut doc = fixture();
    let mut ev = NoEval;
    let mut n = Netlister::new();
    assert_eq!(n.update(&mut doc, &mut ev, InstRef::Page(0), true), 1);
    let NVal::List(v) = n.make(&mut doc, &mut ev, InstRef::Page(0)) else {
        panic!("not a list")
    };
    assert_eq!(v.first(), Some(&NVal::Str("globals".into())));
    assert_eq!(v.get(2), Some(&NVal::Str("circuit".into())));
    let Some(NVal::List(globals)) = v.get(1) else {
        panic!("globals")
    };
    assert_eq!(globals.len(), 4);
    assert_eq!(globals.get(1), Some(&NVal::Int(-1)));
    let Some(NVal::List(ckt)) = v.get(3) else {
        panic!("circuit")
    };
    // nmos, pmos, then the page itself, whose handle is the page instance
    assert_eq!(ckt.len(), 3);
    let Some(NVal::List(top)) = ckt.last() else {
        panic!("top")
    };
    assert_eq!(top.get(1), Some(&NVal::Str("inv".into())));
    assert_eq!(top.get(3), Some(&NVal::Inst(InstRef::Page(0))));
    // net names and positions
    let obj = doc.pages.first().and_then(|p| p.object()).expect("page 1");
    let g = n
        .net_named(&mut doc, &mut ev, obj, Some(InstRef::Page(0)), "out")
        .expect("net out");
    assert_eq!(
        n.net_names(&mut doc, &mut ev, &g, obj, "", Some(InstRef::Page(0))),
        vec!["out".to_string()]
    );
    assert!(n.net_position(&mut doc, &mut ev, &g, obj).is_some());
    assert!(n
        .net_named(&mut doc, &mut ev, obj, None, "nosuch")
        .is_none());
}
