// SPDX-License-Identifier: MIT
//! `rxcircuit number <drawing.ps>`: number the components of a drawing, or check them.

use crate::convert::{parse_page, Fail};
use crate::script::new_script;
use crate::simulate::{call, on_big_stack};
use rxc_format::Env;
use rxc_script::{InterpEval, Script};

#[derive(Default)]
struct Options {
    drawing: String,
    renumber: bool,
    check: bool,
    out: Option<String>,
    page: Option<usize>,
}

fn parse(args: &[String]) -> Result<Options, Fail> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || {
            it.next()
                .ok_or_else(|| Fail::Usage(format!("{a} needs a value")))
        };
        match a.as_str() {
            "--renumber" => o.renumber = true,
            "--check" => o.check = true,
            "-o" => o.out = Some(value()?.clone()),
            "--page" => o.page = Some(parse_page(value()?)?),
            _ if a.starts_with('-') => return Err(Fail::Usage(format!("unknown option {a}"))),
            _ if o.drawing.is_empty() => o.drawing = a.clone(),
            _ => return Err(Fail::Usage(format!("unexpected argument {a}"))),
        }
    }
    if o.drawing.is_empty() {
        return Err(Fail::Usage("expected <drawing.ps>".into()));
    }
    if o.check && (o.renumber || o.out.is_some()) {
        return Err(Fail::Usage("--check changes and saves nothing".into()));
    }
    Ok(o)
}

fn run_here(env: Env, o: &Options) -> Result<(), Fail> {
    if !std::path::Path::new(&o.drawing).is_file() {
        return Err(Fail::Run(format!("there is no file {}", o.drawing)));
    }
    let mut s = new_script(env);
    let word = |w: &str| w.to_string();
    call(
        &mut s,
        &[word("xcircuit::page"), word("load"), o.drawing.clone()],
    )?;
    let busy = || Fail::Run("the drawing is busy".into());
    // the pages the file filled
    let first = s.engine.try_borrow().map_err(|_| busy())?.doc.page;
    let pages: Vec<usize> = {
        let e = s.engine.try_borrow().map_err(|_| busy())?;
        let drawn = |p: &usize| {
            let object = e.doc.pages.get(*p).and_then(|p| p.object());
            object
                .and_then(|o| e.doc.obj(o))
                .is_some_and(|o| !o.parts.is_empty())
        };
        match o.page {
            Some(p) => vec![p - 1],
            None => e.page_list().into_iter().filter(drawn).collect(),
        }
    };
    let (mut changed, mut bad) = (0, false);
    for &p in &pages {
        call(&mut s, &[word("xcircuit::page"), (p + 1).to_string()])?;
        let Script { interp, engine, .. } = &mut s;
        let mut e = engine.try_borrow_mut().map_err(|_| busy())?;
        let mut ev = InterpEval(interp);
        let name = e.top_obj().map(|o| e.doc.name(o).to_string());
        let name = name.unwrap_or_default();
        if o.check {
            // a page without a circuit has nothing to number
            let text = match e.check_numbers(&mut ev) {
                Ok(r) => {
                    bad |= !r.is_good();
                    r.to_string()
                }
                Err(_) => "This page has no circuit.".into(),
            };
            println!("{name}: {text}");
            continue;
        }
        for (old, new) in e.number_parts(o.renumber, &mut ev).unwrap_or_default() {
            println!("{name}: {old} -> {new}");
            changed += 1;
        }
    }
    if o.check {
        return if bad {
            Err(Fail::Run(
                "some components have no number of their own".into(),
            ))
        } else {
            Ok(())
        };
    }
    if changed == 0 {
        println!("Nothing to number.");
        if o.out.is_none() {
            return Ok(());
        }
    }
    let Script { interp, engine, .. } = &mut s;
    let mut e = engine.try_borrow_mut().map_err(|_| busy())?;
    let old = e.doc.pages.get(first).and_then(|p| p.filename.clone());
    let to = o.out.clone().unwrap_or_else(|| o.drawing.clone());
    // the pages of one file have one file name
    for p in e.doc.pages.iter_mut().filter(|p| p.filename == old) {
        p.filename = Some(to.clone());
    }
    e.save_page(first, &to, &mut InterpEval(interp))
        .map_err(Fail::Run)?;
    println!("Saved {to}");
    Ok(())
}

pub fn number(env: Env, args: &[String]) -> Result<(), Fail> {
    let o = parse(args)?;
    on_big_stack(move || run_here(env, &o))
}
