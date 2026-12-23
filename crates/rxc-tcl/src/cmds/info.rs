// SPDX-License-Identifier: MIT
//! `info`, `namespace`, `package`, `interp`, `trace`.

use super::{get_index, reg};
use crate::glob::glob_match;
use crate::interp::{join_ns, norm_ns, split_qual, Command, Interp};
use crate::list::{format_list, parse_list};
use crate::value::get_int;
use crate::{wrong_args, TclError, TclResult};
use std::rc::Rc;

pub(crate) fn register(it: &mut Interp) {
    reg(it, "info", cmd_info);
    reg(it, "namespace", cmd_namespace);
    reg(it, "package", cmd_package);
    reg(it, "interp", cmd_interp);
    reg(it, "trace", cmd_trace);
    for f in crate::expr::MATH_FUNCS {
        let name = f.to_string();
        it.register(
            &format!("::tcl::mathfunc::{f}"),
            Rc::new(move |it: &mut Interp, a: &[String]| {
                crate::expr::call_math_func(it, &name, &a[1..])
            }),
        );
    }
    for op in [
        "+", "-", "*", "/", "%", "**", "<<", ">>", "&", "|", "^", "~", "!", "==", "!=", "<", ">",
        "<=", ">=", "eq", "ne", "in", "ni",
    ] {
        let o = op.to_string();
        it.register(
            &format!("::tcl::mathop::{op}"),
            Rc::new(move |it: &mut Interp, a: &[String]| {
                crate::expr::call_math_op(it, &o, &a[1..])
            }),
        );
    }
}

fn bool_str(b: bool) -> String {
    if b { "1" } else { "0" }.into()
}

fn get_proc(it: &Interp, name: &str) -> Result<Rc<crate::interp::Proc>, TclError> {
    match it.resolve_cmd(name) {
        Some((_, Command::Proc(p))) => Ok(p),
        _ => Err(TclError::msg(format!("\"{name}\" isn't a procedure"))),
    }
}

/// Commands matching a (possibly qualified) pattern.
fn list_cmds(it: &Interp, pat: Option<&str>, procs_only: bool) -> Vec<String> {
    let want = |c: &Command| !procs_only || matches!(c, Command::Proc(_));
    let mut out: Vec<String> = Vec::new();
    match pat.map(split_qual) {
        Some((Some(q), tail)) => {
            let full = pat.unwrap_or("");
            let ns = if full.starts_with("::") {
                Some(norm_ns(q))
            } else {
                it.resolve_ns_name(q)
            };
            if let Some(ns) = ns.and_then(|n| it.nss.get(&n).map(|x| (n, x))) {
                let (nsname, n) = ns;
                let prefix = join_ns(&nsname, "");
                for (k, c) in &n.cmds {
                    if want(c) && glob_match(tail, k, false) {
                        out.push(format!("{prefix}{k}"));
                    }
                }
            }
        }
        other => {
            let tail = other.map(|(_, t)| t).unwrap_or("*");
            let cur = it.cur_ns();
            let mut seen = std::collections::HashSet::new();
            for ns in [cur.as_str(), "::"] {
                if let Some(n) = it.nss.get(ns) {
                    for (k, c) in &n.cmds {
                        if want(c) && glob_match(tail, k, false) && seen.insert(k.clone()) {
                            if procs_only && ns != cur && cur != "::" {
                                continue;
                            }
                            out.push(k.clone());
                        }
                    }
                }
                if cur == "::" {
                    break;
                }
            }
        }
    }
    out.sort();
    out
}

fn cmd_info(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "args",
        "body",
        "class",
        "cmdcount",
        "commands",
        "complete",
        "coroutine",
        "default",
        "errorstack",
        "exists",
        "frame",
        "functions",
        "globals",
        "hostname",
        "level",
        "library",
        "loaded",
        "locals",
        "nameofexecutable",
        "object",
        "patchlevel",
        "procs",
        "script",
        "sharedlibextension",
        "tclversion",
        "vars",
    ];
    if a.len() < 2 {
        return Err(wrong_args("info subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let args = &a[2..];
    let w = |u: &str| wrong_args(&format!("info {sub}{u}"));
    match sub {
        "args" => {
            if args.len() != 1 {
                return Err(w(" procname"));
            }
            let p = get_proc(it, &args[0])?;
            let v: Vec<&str> = p.args.iter().map(|(n, _)| n.as_str()).collect();
            Ok(format_list(&v))
        }
        "body" => {
            if args.len() != 1 {
                return Err(w(" procname"));
            }
            Ok(get_proc(it, &args[0])?.body.clone())
        }
        "default" => {
            if args.len() != 3 {
                return Err(w(" procname arg varname"));
            }
            let p = get_proc(it, &args[0])?;
            let Some((_, d)) = p.args.iter().find(|(n, _)| *n == args[1]) else {
                return Err(TclError::msg(format!(
                    "procedure \"{}\" doesn't have an argument \"{}\"",
                    args[0], args[1]
                )));
            };
            match d {
                Some(d) => {
                    it.set_var2(&args[2], d.clone())?;
                    Ok("1".into())
                }
                None => {
                    it.set_var2(&args[2], String::new())?;
                    Ok("0".into())
                }
            }
        }
        "cmdcount" => Ok(it.cmd_count.to_string()),
        "commands" | "procs" => {
            if args.len() > 1 {
                return Err(w(" ?pattern?"));
            }
            Ok(format_list(&list_cmds(
                it,
                args.first().map(|s| s.as_str()),
                sub == "procs",
            )))
        }
        "complete" => {
            if args.len() != 1 {
                return Err(w(" command"));
            }
            Ok(bool_str(crate::parse::is_complete(&args[0])))
        }
        "exists" => {
            if args.len() != 1 {
                return Err(w(" varName"));
            }
            Ok(bool_str(it.var_exists(&args[0])))
        }
        "functions" => {
            let pat = args.first().map(|s| s.as_str()).unwrap_or("*");
            let v: Vec<&str> = crate::expr::MATH_FUNCS
                .iter()
                .copied()
                .filter(|f| glob_match(pat, f, false))
                .collect();
            Ok(format_list(&v))
        }
        "globals" | "locals" | "vars" => {
            if args.len() > 1 {
                return Err(w(" ?pattern?"));
            }
            let pat = args.first().map(|s| s.as_str());
            let names: Vec<String> = match sub {
                "globals" => it.ns_var_names("::"),
                "locals" => {
                    if it.frames.get(it.cur).is_some_and(|f| f.locals.is_some()) {
                        it.frame_var_names(true)
                    } else {
                        vec![]
                    }
                }
                _ => {
                    if let Some((Some(q), _)) = pat.map(split_qual) {
                        let full = pat.unwrap_or("");
                        let ns = if full.starts_with("::") {
                            Some(norm_ns(q))
                        } else {
                            it.resolve_ns_name(q)
                        };
                        let tail = split_qual(full).1;
                        let names = ns.map(|n| it.ns_var_names(&n)).unwrap_or_default();
                        let v: Vec<String> = names
                            .into_iter()
                            .filter(|k| glob_match(tail, k, false))
                            .map(|k| format!("{q}::{k}"))
                            .collect();
                        return Ok(format_list(&v));
                    }
                    it.frame_var_names(false)
                }
            };
            let v: Vec<String> = names
                .into_iter()
                .filter(|k| pat.is_none_or(|p| glob_match(p, k, false)))
                .collect();
            Ok(format_list(&v))
        }
        "hostname" => Ok(std::env::var("HOSTNAME").unwrap_or_else(|_| "localhost".into())),
        "level" => {
            let lvl = it.frames.get(it.cur).map(|f| f.level).unwrap_or(0);
            match args.first() {
                None => Ok(lvl.to_string()),
                Some(n) => {
                    let n = get_int(n)?;
                    let target = if n > 0 { n } else { lvl as i64 + n };
                    if target < 1 || target > lvl as i64 {
                        return Err(TclError::msg(format!("bad level \"{}\"", args[0])));
                    }
                    let idx = it
                        .level_frame(&format!("#{target}"))
                        .ok_or_else(|| TclError::msg(format!("bad level \"{}\"", args[0])))?;
                    Ok(format_list(&it.frames[idx].words))
                }
            }
        }
        "frame" => {
            let lvl = it.frames.get(it.cur).map(|f| f.level).unwrap_or(0);
            match args.first() {
                None => Ok((lvl + 1).to_string()),
                Some(_) => Ok("type eval line 1".into()),
            }
        }
        "library" => Ok(String::new()),
        "loaded" => Ok(String::new()),
        "nameofexecutable" => Ok(std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default()),
        "patchlevel" => Ok(super::PATCHLEVEL.into()),
        "tclversion" => Ok(super::VERSION.into()),
        "script" => {
            if let Some(f) = args.first() {
                it.script_file = f.clone();
            }
            Ok(it.script_file.clone())
        }
        "sharedlibextension" => Ok(if cfg!(windows) {
            ".dll"
        } else if cfg!(target_os = "macos") {
            ".dylib"
        } else {
            ".so"
        }
        .into()),
        "errorstack" => Ok(String::new()),
        "coroutine" => Ok(String::new()),
        _ => Err(TclError::msg(format!("info {sub} is not supported"))),
    }
}

fn cmd_namespace(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "children",
        "code",
        "current",
        "delete",
        "ensemble",
        "eval",
        "exists",
        "export",
        "forget",
        "import",
        "inscope",
        "origin",
        "parent",
        "path",
        "qualifiers",
        "tail",
        "unknown",
        "upvar",
        "which",
    ];
    if a.len() < 2 {
        return Err(wrong_args("namespace subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let args = &a[2..];
    let w = |u: &str| wrong_args(&format!("namespace {sub} {u}"));
    match sub {
        "current" => Ok(it.cur_ns()),
        "eval" => {
            if args.len() < 2 {
                return Err(w("name arg ?arg...?"));
            }
            let full = it.abs_ns_name(&args[0]);
            it.ensure_ns(&full);
            let script = super::control::concat_args(&args[1..]);
            let saved = it.push_frame(None, full.clone(), a.to_vec());
            let r = it.eval_script(&script);
            it.pop_frame(saved);
            r.map_err(|e| it.frame_info(e, &format!("in namespace eval \"{full}\" script")))
        }
        "inscope" => {
            if args.len() < 2 {
                return Err(w("name script ?arg ...?"));
            }
            let Some(full) = it.resolve_ns_name(&args[0]) else {
                return Err(TclError::msg(format!(
                    "namespace \"{}\" not found in \"{}\"",
                    args[0],
                    it.cur_ns()
                )));
            };
            let mut script = args[1].clone();
            if args.len() > 2 {
                script.push(' ');
                script.push_str(&format_list(&args[2..]));
            }
            let saved = it.push_frame(None, full.clone(), a.to_vec());
            let r = it.eval_script(&script);
            it.pop_frame(saved);
            r.map_err(|e| it.frame_info(e, &format!("in namespace inscope \"{full}\" script")))
        }
        "code" => {
            if args.len() != 1 {
                return Err(w("arg"));
            }
            if args[0].starts_with("::namespace inscope ") {
                return Ok(args[0].clone());
            }
            Ok(format_list(&[
                "::namespace",
                "inscope",
                &it.cur_ns(),
                &args[0],
            ]))
        }
        "children" => {
            if args.len() > 2 {
                return Err(w("?name? ?pattern?"));
            }
            let ns = match args.first() {
                Some(n) => it.resolve_ns_name(n).ok_or_else(|| {
                    TclError::msg(format!(
                        "namespace \"{n}\" not found in \"{}\"",
                        it.cur_ns()
                    ))
                })?,
                None => it.cur_ns(),
            };
            let mut kids = it
                .nss
                .get(&ns)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            if let Some(p) = args.get(1) {
                let p = if p.starts_with("::") {
                    p.clone()
                } else {
                    join_ns(&ns, p)
                };
                kids.retain(|k| glob_match(&p, k, false));
            }
            kids.sort();
            Ok(format_list(&kids))
        }
        "exists" => {
            if args.len() != 1 {
                return Err(w("name"));
            }
            Ok(bool_str(it.resolve_ns_name(&args[0]).is_some()))
        }
        "delete" => {
            for n in args {
                let Some(full) = it.resolve_ns_name(n) else {
                    return Err(TclError::msg(format!(
                        "unknown namespace \"{n}\" in namespace delete command"
                    )));
                };
                if full != "::" {
                    it.delete_ns(&full);
                }
            }
            Ok(String::new())
        }
        "qualifiers" => {
            if args.len() != 1 {
                return Err(w("string"));
            }
            Ok(match split_qual(&args[0]) {
                (Some(q), _) => {
                    if q.is_empty() && args[0].starts_with("::") {
                        String::new()
                    } else {
                        q.to_string()
                    }
                }
                (None, _) => String::new(),
            })
        }
        "tail" => {
            if args.len() != 1 {
                return Err(w("string"));
            }
            Ok(split_qual(&args[0]).1.to_string())
        }
        "parent" => {
            let ns = match args.first() {
                Some(n) => it.resolve_ns_name(n).ok_or_else(|| {
                    TclError::msg(format!(
                        "namespace \"{n}\" not found in \"{}\"",
                        it.cur_ns()
                    ))
                })?,
                None => it.cur_ns(),
            };
            if ns == "::" {
                return Ok(String::new());
            }
            Ok(it
                .nss
                .get(&ns)
                .map(|n| n.parent.clone())
                .unwrap_or_default())
        }
        "which" => {
            let (kind, name) = match args {
                [n] => ("-command", n),
                [k, n] => (get_index(k, &["-command", "-variable"], "option")?, n),
                _ => return Err(w("?-command? ?-variable? name")),
            };
            if kind == "-command" {
                return Ok(it.resolve_cmd_raw(name).map(|(f, _)| f).unwrap_or_default());
            }
            // variable: qualified name of a visible namespace/global variable
            if name.contains("::") {
                let (q, tail) = split_qual(name);
                let ns = if name.starts_with("::") {
                    Some(norm_ns(q.unwrap_or("")))
                } else {
                    it.resolve_ns_name(q.unwrap_or(""))
                };
                if let Some(ns) = ns {
                    if it.nss.get(&ns).is_some_and(|n| n.vars.contains_key(tail)) {
                        return Ok(join_ns(&ns, tail));
                    }
                }
                return Ok(String::new());
            }
            let cur = it.cur_ns();
            for ns in [cur.as_str(), "::"] {
                if it
                    .nss
                    .get(ns)
                    .is_some_and(|n| n.vars.contains_key(name.as_str()))
                {
                    return Ok(join_ns(ns, name));
                }
            }
            Ok(String::new())
        }
        "export" => {
            let cur = it.cur_ns();
            let mut pats = args;
            if pats.first().map(|s| s.as_str()) == Some("-clear") {
                if let Some(n) = it.nss.get_mut(&cur) {
                    n.exports.clear();
                }
                pats = &pats[1..];
            }
            if args.is_empty() {
                return Ok(format_list(
                    &it.nss
                        .get(&cur)
                        .map(|n| n.exports.clone())
                        .unwrap_or_default(),
                ));
            }
            if let Some(n) = it.nss.get_mut(&cur) {
                for p in pats {
                    if !n.exports.contains(p) {
                        n.exports.push(p.clone());
                    }
                }
            }
            Ok(String::new())
        }
        "import" => {
            let mut force = false;
            let mut pats = args;
            if pats.first().map(|s| s.as_str()) == Some("-force") {
                force = true;
                pats = &pats[1..];
            }
            let cur = it.cur_ns();
            if pats.is_empty() {
                let v: Vec<String> = it
                    .nss
                    .get(&cur)
                    .map(|n| {
                        n.cmds
                            .iter()
                            .filter(|(_, c)| matches!(c, Command::Import(_)))
                            .map(|(k, _)| k.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                return Ok(format_list(&v));
            }
            for p in pats {
                let (q, tail) = split_qual(p);
                let Some(q) = q else {
                    return Err(TclError::msg(format!(
                        "unknown namespace in import pattern \"{p}\""
                    )));
                };
                let src = if p.starts_with("::") {
                    Some(norm_ns(q))
                } else {
                    it.resolve_ns_name(q)
                };
                let Some(src) = src.filter(|s| it.nss.contains_key(s)) else {
                    return Err(TclError::msg(format!(
                        "unknown namespace in import pattern \"{p}\""
                    )));
                };
                let (names, exports): (Vec<String>, Vec<String>) = match it.nss.get(&src) {
                    Some(n) => (n.cmds.keys().cloned().collect(), n.exports.clone()),
                    None => (vec![], vec![]),
                };
                let mut names = names;
                names.sort();
                for name in names {
                    if !glob_match(tail, &name, false)
                        || !exports.iter().any(|e| glob_match(e, &name, false))
                    {
                        continue;
                    }
                    let exists = it.nss.get(&cur).is_some_and(|n| n.cmds.contains_key(&name));
                    if exists && !force {
                        return Err(TclError::msg(format!(
                            "can't import command \"{name}\": already exists"
                        )));
                    }
                    let target = join_ns(&src, &name);
                    if let Some(n) = it.nss.get_mut(&cur) {
                        n.cmds.insert(name, Command::Import(target));
                    }
                }
            }
            Ok(String::new())
        }
        "forget" => {
            let cur = it.cur_ns();
            for p in args {
                let tail = split_qual(p).1.to_string();
                if let Some(n) = it.nss.get_mut(&cur) {
                    n.cmds.retain(|k, c| {
                        !(matches!(c, Command::Import(_)) && glob_match(&tail, k, false))
                    });
                }
            }
            Ok(String::new())
        }
        "origin" => {
            if args.len() != 1 {
                return Err(w("name"));
            }
            match it.resolve_cmd(&args[0]) {
                Some((f, _)) => {
                    // resolve_cmd follows imports; report the original's name
                    let mut name = it
                        .resolve_cmd_raw(&args[0])
                        .map(|(n, _)| n)
                        .unwrap_or(f.clone());
                    for _ in 0..16 {
                        let (q, tail) = split_qual(&name);
                        let ns = norm_ns(q.unwrap_or("::"));
                        match it.nss.get(&ns).and_then(|n| n.cmds.get(tail)) {
                            Some(Command::Import(t)) => name = t.clone(),
                            _ => break,
                        }
                    }
                    Ok(name)
                }
                None => Err(TclError::msg(format!(
                    "invalid command name \"{}\"",
                    args[0]
                ))),
            }
        }
        "path" => {
            let cur = it.cur_ns();
            match args.first() {
                None => Ok(format_list(
                    &it.nss.get(&cur).map(|n| n.path.clone()).unwrap_or_default(),
                )),
                Some(l) => {
                    let mut v = Vec::new();
                    for p in parse_list(l)? {
                        let n = it.resolve_ns_name(&p).ok_or_else(|| {
                            TclError::msg(format!("namespace \"{p}\" not found in \"{cur}\""))
                        })?;
                        v.push(n);
                    }
                    if let Some(n) = it.nss.get_mut(&cur) {
                        n.path = v;
                    }
                    Ok(String::new())
                }
            }
        }
        "upvar" => {
            if args.is_empty() || args.len() % 2 == 0 {
                return Err(w("ns ?otherVar myVar ...?"));
            }
            let Some(ns) = it.resolve_ns_name(&args[0]) else {
                return Err(TclError::msg(format!(
                    "namespace \"{}\" not found in \"{}\"",
                    args[0],
                    it.cur_ns()
                )));
            };
            for p in args[1..].chunks(2) {
                let other = if p[0].starts_with("::") {
                    p[0].clone()
                } else {
                    join_ns(&ns, &p[0])
                };
                let cur = it.cur;
                it.link_var(cur, &other, &p[1])?;
            }
            Ok(String::new())
        }
        "unknown" => Ok(String::new()),
        "ensemble" => ensemble(it, args),
        _ => Err(TclError::msg(format!("namespace {sub} is not supported"))),
    }
}

fn ensemble(it: &mut Interp, args: &[String]) -> TclResult {
    let Some(sub) = args.first() else {
        return Err(wrong_args("namespace ensemble subcommand ?arg ...?"));
    };
    let sub = get_index(sub, &["configure", "create", "exists"], "subcommand")?;
    match sub {
        "exists" => {
            let name = args.get(1).cloned().unwrap_or_default();
            Ok(bool_str(it.resolve_cmd(&name).is_some()))
        }
        "create" => {
            let ns = it.cur_ns();
            let mut cmdname = ns.clone();
            let mut map: Vec<(String, String)> = Vec::new();
            let mut subs: Option<Vec<String>> = None;
            let mut k = 1;
            while k + 1 < args.len() {
                match args[k].as_str() {
                    "-command" => cmdname = args[k + 1].clone(),
                    "-map" => {
                        let l = parse_list(&args[k + 1])?;
                        map = l
                            .chunks(2)
                            .filter(|c| c.len() == 2)
                            .map(|c| (c[0].clone(), c[1].clone()))
                            .collect();
                    }
                    "-subcommands" => subs = Some(parse_list(&args[k + 1])?),
                    _ => {}
                }
                k += 2;
            }
            if cmdname == "::" {
                return Err(TclError::msg(
                    "can't create ensemble for the global namespace",
                ));
            }
            let ns2 = ns.clone();
            let f = move |it: &mut Interp, a: &[String]| -> TclResult {
                let Some(s) = a.get(1) else {
                    return Err(wrong_args(&format!("{} subcommand ?arg ...?", a[0])));
                };
                let mut names: Vec<String> = match &subs {
                    Some(v) => v.clone(),
                    None if !map.is_empty() => map.iter().map(|(k, _)| k.clone()).collect(),
                    None => {
                        let exports = it
                            .nss
                            .get(&ns2)
                            .map(|n| n.exports.clone())
                            .unwrap_or_default();
                        it.nss
                            .get(&ns2)
                            .map(|n| {
                                n.cmds
                                    .keys()
                                    .filter(|k| exports.iter().any(|e| glob_match(e, k, false)))
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default()
                    }
                };
                names.sort();
                let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
                let chosen = get_index(s, &refs, "subcommand")?.to_string();
                let mut words: Vec<String> = match map.iter().find(|(k, _)| *k == chosen) {
                    Some((_, v)) => parse_list(v)?,
                    None => vec![join_ns(&ns2, &chosen)],
                };
                words.extend_from_slice(&a[2..]);
                it.invoke(&words)
            };
            let target = if cmdname.starts_with("::") {
                cmdname.clone()
            } else {
                join_ns(&ns, &cmdname)
            };
            it.register(&target, Rc::new(f));
            Ok(target)
        }
        _ => Ok(String::new()),
    }
}

fn vparse(v: &str) -> Result<Vec<i64>, TclError> {
    let mut out = Vec::new();
    for p in v.split('.') {
        let n: i64 = p
            .parse()
            .map_err(|_| TclError::msg(format!("expected version number but got \"{v}\"")))?;
        out.push(n);
    }
    Ok(out)
}

fn vcompare(a: &str, b: &str) -> Result<i32, TclError> {
    let (x, y) = (vparse(a)?, vparse(b)?);
    let n = x.len().max(y.len());
    for k in 0..n {
        let (p, q) = (
            x.get(k).copied().unwrap_or(0),
            y.get(k).copied().unwrap_or(0),
        );
        if p != q {
            return Ok(if p < q { -1 } else { 1 });
        }
    }
    Ok(0)
}

fn vsatisfies(have: &str, req: &str) -> Result<bool, TclError> {
    if let Some((min, max)) = req.split_once('-') {
        if vcompare(have, min)? < 0 {
            return Ok(false);
        }
        if max.is_empty() {
            return Ok(true);
        }
        return Ok(vcompare(have, max)? < 0);
    }
    let h = vparse(have)?;
    let r = vparse(req)?;
    if h.first() != r.first() {
        return Ok(false);
    }
    Ok(vcompare(have, req)? >= 0)
}

fn cmd_package(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "forget",
        "ifneeded",
        "names",
        "prefer",
        "present",
        "provide",
        "require",
        "unknown",
        "vcompare",
        "versions",
        "vsatisfies",
    ];
    if a.len() < 2 {
        return Err(wrong_args("package option ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "option")?;
    let args = &a[2..];
    let provided = |it: &Interp, n: &str| {
        it.packages
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.clone())
    };
    match sub {
        "provide" => match args {
            [n] => Ok(provided(it, n).unwrap_or_default()),
            [n, v] => {
                vparse(v)?;
                it.packages.retain(|(k, _)| k != n);
                it.packages.push((n.clone(), v.clone()));
                Ok(String::new())
            }
            _ => Err(wrong_args("package provide package ?version?")),
        },
        "require" | "present" => {
            let mut args = args;
            let mut exact = false;
            if args.first().map(|s| s.as_str()) == Some("-exact") {
                exact = true;
                args = &args[1..];
            }
            let Some(name) = args.first() else {
                return Err(wrong_args(&format!(
                    "package {sub} ?-exact? package ?requirement ...?"
                )));
            };
            let reqs = &args[1..];
            let check = |have: &str| -> Result<bool, TclError> {
                if reqs.is_empty() {
                    return Ok(true);
                }
                for r in reqs {
                    if exact {
                        if vcompare(have, r)? == 0 {
                            return Ok(true);
                        }
                    } else if vsatisfies(have, r)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            if provided(it, name).is_none() && sub == "require" {
                // run the best ifneeded script
                let mut cands: Vec<(String, String)> = it
                    .pkg_ifneeded
                    .iter()
                    .filter(|(n, _, _)| n == name)
                    .map(|(_, v, s)| (v.clone(), s.clone()))
                    .collect();
                cands.sort_by(|x, y| vcompare(&y.0, &x.0).unwrap_or(0).cmp(&0));
                for (v, s) in cands {
                    if check(&v)? {
                        it.eval_global(&s)?;
                        break;
                    }
                }
            }
            match provided(it, name) {
                Some(have) => {
                    if check(&have)? {
                        Ok(have)
                    } else {
                        Err(TclError::msg(format!(
                            "version conflict for package \"{name}\": have {have}, need {}",
                            reqs.join(" ")
                        )))
                    }
                }
                None => {
                    if sub == "present" {
                        Err(TclError::msg(format!("package {name} is not present")))
                    } else {
                        Err(TclError::with_code(
                            format!("can't find package {name}"),
                            "TCL PACKAGE UNFOUND",
                        ))
                    }
                }
            }
        }
        "ifneeded" => match args {
            [n, v] => Ok(it
                .pkg_ifneeded
                .iter()
                .find(|(a, b, _)| a == n && b == v)
                .map(|(_, _, s)| s.clone())
                .unwrap_or_default()),
            [n, v, s] => {
                it.pkg_ifneeded.retain(|(a, b, _)| !(a == n && b == v));
                it.pkg_ifneeded.push((n.clone(), v.clone(), s.clone()));
                Ok(String::new())
            }
            _ => Err(wrong_args("package ifneeded package version ?script?")),
        },
        "names" => {
            let mut v: Vec<String> = it.packages.iter().map(|(k, _)| k.clone()).collect();
            for (n, _, _) in &it.pkg_ifneeded {
                if !v.contains(n) {
                    v.push(n.clone());
                }
            }
            Ok(format_list(&v))
        }
        "versions" => {
            let n = args.first().cloned().unwrap_or_default();
            let v: Vec<String> = it
                .pkg_ifneeded
                .iter()
                .filter(|(a, _, _)| *a == n)
                .map(|(_, b, _)| b.clone())
                .collect();
            Ok(format_list(&v))
        }
        "forget" => {
            for n in args {
                it.packages.retain(|(k, _)| k != n);
                it.pkg_ifneeded.retain(|(k, _, _)| k != n);
            }
            Ok(String::new())
        }
        "vcompare" => match args {
            [x, y] => Ok(vcompare(x, y)?.to_string()),
            _ => Err(wrong_args("package vcompare version1 version2")),
        },
        "vsatisfies" => {
            if args.len() < 2 {
                return Err(wrong_args("package vsatisfies version ?requirement ...?"));
            }
            for r in &args[1..] {
                if vsatisfies(&args[0], r)? {
                    return Ok("1".into());
                }
            }
            Ok("0".into())
        }
        "prefer" => Ok("stable".into()),
        _ => Ok(String::new()),
    }
}

fn cmd_interp(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "alias",
        "aliases",
        "bgerror",
        "cancel",
        "create",
        "debug",
        "delete",
        "eval",
        "exists",
        "expose",
        "hide",
        "hidden",
        "invokehidden",
        "issafe",
        "limit",
        "marktrusted",
        "recursionlimit",
        "share",
        "slaves",
        "target",
        "transfer",
    ];
    if a.len() < 2 {
        return Err(wrong_args("interp cmd ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "option")?;
    let args = &a[2..];
    let this = |p: &str| -> Result<(), TclError> {
        if p.is_empty() || p == "{}" {
            Ok(())
        } else {
            Err(TclError::msg(format!("could not find interpreter \"{p}\"")))
        }
    };
    match sub {
        "alias" => match args {
            [src, name] => {
                this(src)?;
                match it.resolve_cmd_raw(name) {
                    Some((_, Command::Alias(t))) => Ok(format_list(&t)),
                    _ => Err(TclError::msg(format!("alias \"{name}\" not found"))),
                }
            }
            [src, name, empty] if empty.is_empty() => {
                this(src)?;
                it.delete_cmd(name);
                Ok(String::new())
            }
            [src, name, tgt, cmd, rest @ ..] => {
                this(src)?;
                this(tgt)?;
                let mut w = vec![cmd.clone()];
                w.extend_from_slice(rest);
                it.define_cmd(name, Command::Alias(w))?;
                Ok(name.clone())
            }
            _ => Err(wrong_args(
                "interp alias slavePath slaveCmd ?masterPath masterCmd? ?arg ...?",
            )),
        },
        "aliases" => {
            let mut v = Vec::new();
            for (nsname, n) in &it.nss {
                for (k, c) in &n.cmds {
                    if matches!(c, Command::Alias(_)) {
                        v.push(if nsname == "::" {
                            k.clone()
                        } else {
                            join_ns(nsname, k)
                        });
                    }
                }
            }
            v.sort();
            Ok(format_list(&v))
        }
        "recursionlimit" => {
            if let Some(p) = args.first() {
                this(p)?;
            }
            if let Some(n) = args.get(1) {
                let n = get_int(n)?;
                if n <= 0 {
                    return Err(TclError::msg("recursion limit must be > 0"));
                }
                it.max_depth = (n as usize).min(100_000);
            }
            Ok(it.max_depth.to_string())
        }
        "exists" => Ok(bool_str(args.first().is_none_or(|p| p.is_empty()))),
        "eval" => {
            let Some(p) = args.first() else {
                return Err(wrong_args("interp eval path arg ?arg ...?"));
            };
            this(p)?;
            let s = super::control::concat_args(&args[1..]);
            it.eval_global(&s)
        }
        "issafe" => Ok("0".into()),
        "slaves" => Ok(String::new()),
        "target" => Ok(String::new()),
        _ => Err(TclError::msg(format!("interp {sub} is not supported"))),
    }
}

fn cmd_trace(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("trace option ?arg ...?"));
    }
    let sub = get_index(
        &a[1],
        &["add", "info", "remove", "variable", "vdelete", "vinfo"],
        "option",
    )?;
    let args = &a[2..];
    let old_ops = |s: &str| -> Vec<String> {
        s.chars()
            .filter_map(|c| match c {
                'r' => Some("read".to_string()),
                'w' => Some("write".to_string()),
                'u' => Some("unset".to_string()),
                'a' => Some("array".to_string()),
                _ => None,
            })
            .collect()
    };
    match sub {
        "add" | "remove" => {
            if args.len() != 4 {
                return Err(wrong_args(&format!("trace {sub} type name opList command")));
            }
            let ty = get_index(&args[0], &["command", "execution", "variable"], "option")?;
            if ty != "variable" {
                // command/execution traces are accepted and ignored
                return Ok(String::new());
            }
            let mut ops = Vec::new();
            for o in parse_list(&args[2])? {
                ops.push(
                    get_index(&o, &["array", "read", "unset", "write"], "operation")?.to_string(),
                );
            }
            if ops.is_empty() {
                return Err(TclError::msg(
                    "bad operation list \"\": must be one or more of array, read, unset, or write",
                ));
            }
            if sub == "add" {
                it.add_trace(&args[1], ops, args[3].clone(), false)?;
            } else {
                it.remove_trace(&args[1], &ops, &args[3]);
            }
            Ok(String::new())
        }
        "info" => {
            if args.len() != 2 {
                return Err(wrong_args("trace info type name"));
            }
            let ty = get_index(&args[0], &["command", "execution", "variable"], "option")?;
            if ty != "variable" {
                return Ok(String::new());
            }
            let v: Vec<String> = it
                .trace_info(&args[1])
                .into_iter()
                .map(|(ops, cmd)| format_list(&[format_list(&ops), cmd]))
                .collect();
            Ok(format_list(&v))
        }
        "variable" | "vdelete" => {
            if args.len() != 3 {
                return Err(wrong_args(&format!("trace {sub} name ops command")));
            }
            let ops = old_ops(&args[1]);
            if sub == "variable" {
                it.add_trace(&args[0], ops, args[2].clone(), true)?;
            } else {
                it.remove_trace(&args[0], &ops, &args[2]);
            }
            Ok(String::new())
        }
        "vinfo" => {
            let name = args.first().cloned().unwrap_or_default();
            let v: Vec<String> = it
                .trace_info(&name)
                .into_iter()
                .map(|(ops, cmd)| {
                    let letters: String = ops.iter().filter_map(|o| o.chars().next()).collect();
                    format_list(&[letters, cmd])
                })
                .collect();
            Ok(format_list(&v))
        }
        _ => Ok(String::new()),
    }
}
