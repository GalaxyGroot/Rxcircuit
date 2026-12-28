// SPDX-License-Identifier: MIT
//! `rxcircuit simulate <drawing.ps> [test.cir] [options]`: what the console's `simulate`
//! does ([`rxc_script::sim`]), for a drawing from a file.

use crate::convert::{parse_page, Fail};
use crate::script::{new_script, STACK};
use rxc_format::Env;
use rxc_script::Script;

/// The words after `simulate`: the drawing, its page, and the words of the Tcl command.
fn parse(args: &[String]) -> Result<(String, Option<usize>, Vec<String>), Fail> {
    let mut words = Vec::new();
    let mut page = None;
    let mut it = args.iter();
    let drawing = it
        .next()
        .filter(|a| !a.starts_with('-'))
        .ok_or_else(|| Fail::Usage("expected <drawing.ps>".into()))?;
    while let Some(a) = it.next() {
        match a.strip_prefix("--page") {
            Some("") => {
                let v = it
                    .next()
                    .ok_or_else(|| Fail::Usage("--page needs a value".into()))?;
                page = Some(parse_page(v)?);
            }
            Some(v) if v.starts_with('=') => page = Some(parse_page(v.trim_start_matches('='))?),
            _ => words.push(a.clone()),
        }
    }
    Ok((drawing.clone(), page, words))
}

pub fn call(s: &mut Script, words: &[String]) -> Result<(), Fail> {
    s.interp
        .call(words)
        .map(|_| ())
        .map_err(|e| Fail::Run(e.message().trim_end().to_string()))
}

fn run_here(env: Env, args: &[String]) -> Result<(), Fail> {
    let (drawing, page, rest) = parse(args)?;
    if !std::path::Path::new(&drawing).is_file() {
        return Err(Fail::Run(format!("there is no file {drawing}")));
    }
    let mut s = new_script(env);
    let word = |w: &str| w.to_string();
    call(&mut s, &[word("xcircuit::page"), word("load"), drawing])?;
    if let Some(p) = page {
        call(&mut s, &[word("xcircuit::page"), p.to_string()])?;
    }
    let mut words = vec![word("simulate")];
    words.extend(rest);
    call(&mut s, &words)
}

/// `rxcircuit simulate`.
pub fn simulate(env: Env, args: &[String]) -> Result<(), Fail> {
    let args = args.to_vec();
    on_big_stack(move || run_here(env, &args))
}

/// Run `f` on a thread with the interpreter's big stack.
pub fn on_big_stack(f: impl FnOnce() -> Result<(), Fail> + Send + 'static) -> Result<(), Fail> {
    std::thread::Builder::new()
        .name("tcl".into())
        .stack_size(STACK)
        .spawn(f)
        .ok()
        .and_then(|h| h.join().ok())
        .unwrap_or_else(|| Err(Fail::Run("the command's thread failed".into())))
}
