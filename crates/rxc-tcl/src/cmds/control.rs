// SPDX-License-Identifier: MIT
//! Control flow, variables and procedures.

use super::{get_index, reg};
use crate::interp::{code_to_result, Command, Interp, Proc};
use crate::list::{format_list, parse_list};
use crate::value::{get_int, parse_int};
use crate::{wrong_args, TclError, TclResult};
use std::rc::Rc;

pub(crate) fn register(it: &mut Interp) {
    reg(it, "set", cmd_set);
    reg(it, "unset", cmd_unset);
    reg(it, "incr", cmd_incr);
    reg(it, "append", cmd_append);
    reg(it, "unknown", cmd_unknown);
    reg(it, "if", cmd_if);
    reg(it, "while", cmd_while);
    reg(it, "for", cmd_for);
    reg(it, "foreach", cmd_foreach);
    reg(it, "lmap", cmd_lmap);
    reg(it, "switch", cmd_switch);
    reg(it, "break", |_, a| {
        if a.len() != 1 {
            Err(wrong_args("break"))
        } else {
            Err(TclError::Break)
        }
    });
    reg(it, "continue", |_, a| {
        if a.len() != 1 {
            Err(wrong_args("continue"))
        } else {
            Err(TclError::Continue)
        }
    });
    reg(it, "proc", cmd_proc);
    reg(it, "return", cmd_return);
    reg(it, "catch", cmd_catch);
    reg(it, "try", cmd_try);
    reg(it, "error", cmd_error);
    reg(it, "throw", cmd_throw);
    reg(it, "eval", cmd_eval);
    reg(it, "uplevel", cmd_uplevel);
    reg(it, "upvar", cmd_upvar);
    reg(it, "global", cmd_global);
    reg(it, "variable", cmd_variable);
    reg(it, "rename", cmd_rename);
    reg(it, "expr", cmd_expr);
    reg(it, "subst", cmd_subst);
    reg(it, "time", cmd_time);
    reg(it, "apply", cmd_apply);
}

fn cmd_set(it: &mut Interp, a: &[String]) -> TclResult {
    match a.len() {
        2 => it.get_var2(&a[1]),
        3 => it.set_var2(&a[1], a[2].clone()),
        _ => Err(wrong_args("set varName ?newValue?")),
    }
}

fn cmd_unset(it: &mut Interp, a: &[String]) -> TclResult {
    let mut i = 1;
    let mut complain = true;
    while i < a.len() {
        match a[i].as_str() {
            "-nocomplain" => {
                complain = false;
                i += 1;
            }
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
    }
    for n in &a[i..] {
        it.unset_var2(n, complain)?;
    }
    Ok(String::new())
}

fn cmd_incr(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 && a.len() != 3 {
        return Err(wrong_args("incr varName ?increment?"));
    }
    let by = match a.get(2) {
        Some(s) => get_int(s)?,
        None => 1,
    };
    let cur = if it.var_exists(&a[1]) {
        let v = it.get_var2(&a[1])?;
        get_int(&v)?
    } else {
        0
    };
    it.set_var2(&a[1], cur.wrapping_add(by).to_string())
}

fn cmd_append(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("append varName ?value ...?"));
    }
    if a.len() == 2 {
        return it.get_var2(&a[1]);
    }
    let mut cur = if it.var_exists(&a[1]) {
        it.get_var2(&a[1])?
    } else {
        String::new()
    };
    for v in &a[2..] {
        crate::value::check_size(cur.len() + v.len())?;
        cur.push_str(v);
    }
    it.set_var2(&a[1], cur)
}

fn cmd_if(it: &mut Interp, a: &[String]) -> TclResult {
    let mut i = 1;
    loop {
        let Some(cond) = a.get(i) else {
            let after = a.get(i.wrapping_sub(1)).cloned().unwrap_or_default();
            return Err(TclError::msg(format!(
                "wrong # args: no expression after \"{after}\" argument"
            )));
        };
        let c = it.expr_bool(cond)?;
        i += 1;
        if a.get(i).map(|s| s.as_str()) == Some("then") {
            i += 1;
        }
        let Some(body) = a.get(i) else {
            return Err(TclError::msg(format!(
                "wrong # args: no script following \"{}\" argument",
                a[i - 1]
            )));
        };
        if c {
            return it.eval_script(body);
        }
        i += 1;
        match a.get(i).map(|s| s.as_str()) {
            None => return Ok(String::new()),
            Some("elseif") => {
                i += 1;
                continue;
            }
            Some("else") => {
                i += 1;
                let Some(body) = a.get(i) else {
                    return Err(TclError::msg(
                        "wrong # args: no script following \"else\" argument",
                    ));
                };
                if i + 1 < a.len() {
                    return Err(TclError::msg(
                        "wrong # args: extra words after \"else\" clause in \"if\" command",
                    ));
                }
                return it.eval_script(body);
            }
            Some(_) => {
                if i + 1 < a.len() {
                    return Err(TclError::msg(
                        "wrong # args: extra words after \"else\" clause in \"if\" command",
                    ));
                }
                return it.eval_script(&a[i]);
            }
        }
    }
}

/// Run a loop body; Ok(false) means `break`.
fn body(it: &mut Interp, b: &str) -> Result<bool, TclError> {
    match it.eval_script(b) {
        Ok(_) | Err(TclError::Continue) => Ok(true),
        Err(TclError::Break) => Ok(false),
        Err(e) => Err(e),
    }
}

fn cmd_while(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 3 {
        return Err(wrong_args("while test command"));
    }
    while it.expr_bool(&a[1])? {
        if !body(it, &a[2])? {
            break;
        }
    }
    Ok(String::new())
}

fn cmd_for(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 5 {
        return Err(wrong_args("for start test next command"));
    }
    it.eval_script(&a[1])?;
    while it.expr_bool(&a[2])? {
        if !body(it, &a[4])? {
            break;
        }
        match it.eval_script(&a[3]) {
            Ok(_) => {}
            Err(TclError::Break) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(String::new())
}

fn foreach_impl(it: &mut Interp, a: &[String], collect: bool, name: &str) -> TclResult {
    if a.len() < 4 || a.len() % 2 != 0 {
        return Err(wrong_args(&format!(
            "{name} varList list ?varList list ...? command"
        )));
    }
    let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    let mut iters = 0usize;
    let mut k = 1;
    while k + 1 < a.len() {
        let vars = parse_list(&a[k])?;
        if vars.is_empty() {
            return Err(TclError::msg(format!("{name} varlist is empty")));
        }
        let vals = parse_list(&a[k + 1])?;
        let n = vals.len().div_ceil(vars.len());
        iters = iters.max(n);
        groups.push((vars, vals));
        k += 2;
    }
    let script = &a[a.len() - 1];
    let mut out = Vec::new();
    for i in 0..iters {
        for (vars, vals) in &groups {
            for (j, v) in vars.iter().enumerate() {
                let val = vals.get(i * vars.len() + j).cloned().unwrap_or_default();
                it.set_var2(v, val).map_err(|e| {
                    TclError::msg(format!("couldn't set loop variable: \"{v}\"")).or_msg(e)
                })?;
            }
        }
        match it.eval_script(script) {
            Ok(r) => {
                if collect {
                    out.push(r);
                }
            }
            Err(TclError::Continue) => {}
            Err(TclError::Break) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(if collect {
        format_list(&out)
    } else {
        String::new()
    })
}

trait OrMsg {
    fn or_msg(self, e: TclError) -> TclError;
}
impl OrMsg for TclError {
    fn or_msg(self, e: TclError) -> TclError {
        let _ = self;
        e
    }
}

fn cmd_foreach(it: &mut Interp, a: &[String]) -> TclResult {
    foreach_impl(it, a, false, "foreach")
}

fn cmd_lmap(it: &mut Interp, a: &[String]) -> TclResult {
    foreach_impl(it, a, true, "lmap")
}

fn cmd_switch(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "switch ?-option ...? string ?pattern body ...? ?default body?";
    let mut i = 1;
    let mut mode = "-exact";
    let mut nocase = false;
    let mut matchvar: Option<String> = None;
    let mut indexvar: Option<String> = None;
    while i < a.len() && a[i].starts_with('-') {
        let opt = a[i].as_str();
        if opt == "--" {
            i += 1;
            break;
        }
        let o = get_index(
            opt,
            &[
                "--",
                "-exact",
                "-glob",
                "-indexvar",
                "-matchvar",
                "-nocase",
                "-regexp",
            ],
            "option",
        )?;
        match o {
            "-exact" | "-glob" | "-regexp" => mode = o,
            "-nocase" => nocase = true,
            "-matchvar" | "-indexvar" => {
                i += 1;
                let Some(v) = a.get(i) else {
                    return Err(TclError::msg(format!(
                        "missing variable name argument to {o} option"
                    )));
                };
                if o == "-matchvar" {
                    matchvar = Some(v.clone());
                } else {
                    indexvar = Some(v.clone());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if (matchvar.is_some() || indexvar.is_some()) && mode != "-regexp" {
        let o = if matchvar.is_some() {
            "-matchvar"
        } else {
            "-indexvar"
        };
        return Err(TclError::msg(format!("{o} option requires -regexp option")));
    }
    let Some(string) = a.get(i) else {
        return Err(wrong_args(usage));
    };
    i += 1;
    let pairs: Vec<String> = if a.len() - i == 1 {
        parse_list(&a[i])?
    } else {
        a[i..].to_vec()
    };
    if pairs.is_empty() {
        return Err(wrong_args(usage));
    }
    if pairs.len() % 2 != 0 {
        return Err(TclError::msg("extra switch pattern with no body"));
    }
    let n = pairs.len() / 2;
    if pairs[pairs.len() - 1] == "-" {
        return Err(TclError::msg(format!(
            "no body specified for pattern \"{}\"",
            pairs[pairs.len() - 2]
        )));
    }
    for k in 0..n {
        let pat = &pairs[2 * k];
        let is_default = k == n - 1 && pat == "default";
        let mut caps: Option<(Vec<char>, crate::regex::Captures)> = None;
        let matched = is_default
            || match mode {
                "-exact" => {
                    if nocase {
                        pat.to_lowercase() == string.to_lowercase()
                    } else {
                        pat == string
                    }
                }
                "-glob" => crate::glob::glob_match(pat, string, nocase),
                _ => {
                    let re = crate::regex::Regex::new(
                        pat,
                        crate::regex::Flags {
                            nocase,
                            ..Default::default()
                        },
                    )?;
                    let t: Vec<char> = string.chars().collect();
                    match re.find_at(&t, 0)? {
                        Some(c) => {
                            caps = Some((t, c));
                            true
                        }
                        None => false,
                    }
                }
            };
        if matched {
            if let Some(mv) = &matchvar {
                let v: Vec<String> = match &caps {
                    Some((t, c)) => c
                        .iter()
                        .map(|g| g.map(|(s, e)| t[s..e].iter().collect()).unwrap_or_default())
                        .collect(),
                    None => vec![],
                };
                it.set_var2(mv, format_list(&v))?;
            }
            if let Some(iv) = &indexvar {
                let v: Vec<String> = match &caps {
                    Some((_, c)) => c
                        .iter()
                        .map(|g| match g {
                            Some((s, e)) => format!("{s} {}", (*e as i64) - 1),
                            None => "-1 -1".into(),
                        })
                        .collect(),
                    None => vec![],
                };
                it.set_var2(iv, format_list(&v))?;
            }
            let mut j = k;
            while j < n && pairs[2 * j + 1] == "-" {
                j += 1;
            }
            if j >= n {
                return Err(TclError::msg(format!(
                    "no body specified for pattern \"{}\"",
                    pairs[2 * k]
                )));
            }
            return it.eval_script(&pairs[2 * j + 1]);
        }
    }
    Ok(String::new())
}

pub(crate) fn parse_args_spec(spec: &str) -> Result<Vec<(String, Option<String>)>, TclError> {
    let mut out = Vec::new();
    for a in parse_list(spec)? {
        let f = parse_list(&a)?;
        match f.len() {
            0 => return Err(TclError::msg("argument with no name")),
            1 => out.push((f[0].clone(), None)),
            2 => out.push((f[0].clone(), Some(f[1].clone()))),
            _ => {
                return Err(TclError::msg(format!(
                    "too many fields in argument specifier \"{a}\""
                )))
            }
        }
        if let Some((n, _)) = out.last() {
            if n.contains("::") {
                return Err(TclError::msg(format!(
                    "formal parameter \"{a}\" is not a simple name"
                )));
            }
            if crate::interp::split_array(n).1.is_some() {
                return Err(TclError::msg(format!(
                    "formal parameter \"{a}\" is an array element"
                )));
            }
        }
    }
    Ok(out)
}

fn cmd_proc(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 4 {
        return Err(wrong_args("proc name args body"));
    }
    let args = parse_args_spec(&a[2])?;
    let (ns, _) = it.cmd_target(&a[1])?;
    let p = Proc {
        args,
        body: a[3].clone(),
        ns,
    };
    it.define_cmd(&a[1], Command::Proc(Rc::new(p)))?;
    Ok(String::new())
}

pub(crate) fn parse_code(s: &str) -> Result<i32, TclError> {
    Ok(match s {
        "ok" => 0,
        "error" => 1,
        "return" => 2,
        "break" => 3,
        "continue" => 4,
        _ => match parse_int(s) {
            Some(i) => i as i32,
            None => {
                return Err(TclError::msg(format!(
                    "bad completion code \"{s}\": must be ok, error, return, break, continue, or an integer"
                )))
            }
        },
    })
}

/// Parse `return`-style options into (code, level, other options).
type ReturnOpts = (i32, i32, Vec<(String, String)>);

pub(crate) fn parse_return_opts(opts: &[String]) -> Result<ReturnOpts, TclError> {
    let mut code = 0;
    let mut level = 1;
    let mut other: Vec<(String, String)> = Vec::new();
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut k = 0;
    while k + 1 < opts.len() {
        if opts[k] == "-options" {
            let d = parse_list(&opts[k + 1])?;
            if d.len() % 2 != 0 {
                return Err(TclError::msg(
                    "bad -options value: expected dictionary but got odd number of elements",
                ));
            }
            for p in d.chunks(2) {
                pairs.push((p[0].clone(), p[1].clone()));
            }
        } else {
            pairs.push((opts[k].clone(), opts[k + 1].clone()));
        }
        k += 2;
    }
    for (key, v) in pairs {
        match key.as_str() {
            "-code" => code = parse_code(&v)?,
            "-level" => {
                level = match parse_int(&v) {
                    Some(l) if l >= 0 => l as i32,
                    _ => {
                        return Err(TclError::msg(format!(
                            "bad -level value: expected non-negative integer but got \"{v}\""
                        )))
                    }
                }
            }
            _ => {
                if let Some(e) = other.iter_mut().find(|(k, _)| *k == key) {
                    e.1 = v;
                } else {
                    other.push((key, v));
                }
            }
        }
    }
    Ok((code, level, other))
}

fn cmd_return(_it: &mut Interp, a: &[String]) -> TclResult {
    let args = &a[1..];
    let (opts, value) = if args.len() % 2 == 1 {
        (&args[..args.len() - 1], args[args.len() - 1].clone())
    } else {
        (args, String::new())
    };
    let (code, level, other) = parse_return_opts(opts)?;
    if level == 0 {
        return code_to_result(code, value, &other);
    }
    Err(TclError::Return {
        value,
        code,
        level,
        opts: other,
    })
}

/// (code, result, options) of an outcome, as `catch` reports them.
pub(crate) fn outcome(it: &mut Interp, r: &TclResult) -> (i32, String, Vec<(String, String)>) {
    match r {
        Ok(v) => (
            0,
            v.clone(),
            vec![("-code".into(), "0".into()), ("-level".into(), "0".into())],
        ),
        Err(e) => {
            let code = e.code();
            let mut o = vec![("-code".to_string(), code.to_string())];
            match e {
                TclError::Error { code: ec, .. } => {
                    it.record_error(e);
                    o.push(("-level".into(), "0".into()));
                    o.push(("-errorcode".into(), ec.clone()));
                    o.push(("-errorinfo".into(), e.error_info()));
                    o.push(("-errorline".into(), it.err_line.to_string()));
                }
                TclError::Return {
                    code: c,
                    level,
                    opts,
                    ..
                } => {
                    o[0].1 = c.to_string();
                    o.push(("-level".into(), level.to_string()));
                    for (k, v) in opts {
                        o.push((k.clone(), v.clone()));
                    }
                }
                _ => o.push(("-level".into(), "0".into())),
            }
            let msg = match e {
                TclError::Break | TclError::Continue => String::new(),
                _ => e.message(),
            };
            (code, msg, o)
        }
    }
}

fn flat(o: &[(String, String)]) -> String {
    let v: Vec<&str> = o
        .iter()
        .flat_map(|(a, b)| [a.as_str(), b.as_str()])
        .collect();
    format_list(&v)
}

fn cmd_catch(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 || a.len() > 4 {
        return Err(wrong_args("catch script ?resultVarName? ?optionVarName?"));
    }
    let r = it.eval_script(&a[1]);
    if let Err(TclError::Exit(c)) = r {
        return Err(TclError::Exit(c));
    }
    let (code, res, opts) = outcome(it, &r);
    if let Some(v) = a.get(2) {
        it.set_var2(v, res)
            .map_err(|_| TclError::msg("couldn't save command result in variable"))?;
    }
    if let Some(v) = a.get(3) {
        it.set_var2(v, flat(&opts))
            .map_err(|_| TclError::msg("couldn't save return options in variable"))?;
    }
    Ok(code.to_string())
}

fn result_from(code: i32, value: String, opts: &[(String, String)]) -> TclResult {
    let get = |k: &str| opts.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
    if code == 2 {
        let c = get("-code").and_then(|s| parse_int(&s)).unwrap_or(0) as i32;
        let level = get("-level").and_then(|s| parse_int(&s)).unwrap_or(1) as i32;
        let rest: Vec<(String, String)> = opts
            .iter()
            .filter(|(k, _)| k != "-code" && k != "-level")
            .cloned()
            .collect();
        return Err(TclError::Return {
            value,
            code: c,
            level,
            opts: rest,
        });
    }
    code_to_result(code, value, opts)
}

fn cmd_try(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("try body ?handler ...? ?finally script?"));
    }
    // parse handlers
    struct H {
        on: bool,
        code: i32,
        pat: Vec<String>,
        vars: Vec<String>,
        script: String,
    }
    let mut handlers: Vec<H> = Vec::new();
    let mut finally: Option<String> = None;
    let mut i = 2;
    while i < a.len() {
        match a[i].as_str() {
            "on" | "trap" => {
                if i + 3 >= a.len() {
                    return Err(TclError::msg(format!(
                        "wrong # args to {} clause: must be \"... {} code variableList script\"",
                        a[i], a[i]
                    )));
                }
                let (Some(x), Some(vl), Some(sc)) = (a.get(i + 1), a.get(i + 2), a.get(i + 3))
                else {
                    return Err(TclError::msg(format!(
                        "wrong # args to {} clause: must be \"... {} {} variableList script\"",
                        a[i],
                        a[i],
                        if a[i] == "on" { "code" } else { "pattern" }
                    )));
                };
                let vars = parse_list(vl)?;
                if vars.len() > 2 {
                    return Err(TclError::msg(
                        "wrong # args to on clause: must be \"... on code variableList script\"",
                    ));
                }
                if a[i] == "on" {
                    handlers.push(H {
                        on: true,
                        code: parse_code(x)?,
                        pat: vec![],
                        vars,
                        script: sc.clone(),
                    });
                } else {
                    handlers.push(H {
                        on: false,
                        code: 1,
                        pat: parse_list(x)?,
                        vars,
                        script: sc.clone(),
                    });
                }
                i += 4;
            }
            "finally" => {
                let Some(sc) = a.get(i + 1) else {
                    return Err(TclError::msg(
                        "wrong # args to finally clause: must be \"... finally script\"",
                    ));
                };
                if i + 2 != a.len() {
                    return Err(TclError::msg("finally clause must be last"));
                }
                finally = Some(sc.clone());
                i += 2;
            }
            other => {
                return Err(TclError::msg(format!(
                    "bad handler \"{other}\": must be finally, on, or trap"
                )));
            }
        }
    }
    let r = it.eval_script(&a[1]);
    if let Err(TclError::Exit(c)) = r {
        return Err(TclError::Exit(c));
    }
    let (code, res, opts) = outcome(it, &r);
    let mut result: TclResult = r;
    let errcode = opts
        .iter()
        .find(|(k, _)| k == "-errorcode")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    for (k, h) in handlers.iter().enumerate() {
        let hit = if h.on {
            h.code == code
        } else {
            code == 1 && {
                let ec = parse_list(&errcode).unwrap_or_default();
                h.pat.len() <= ec.len() && h.pat.iter().zip(ec.iter()).all(|(p, e)| p == e)
            }
        };
        if hit {
            if let Some(v) = h.vars.first() {
                it.set_var2(v, res.clone())?;
            }
            if let Some(v) = h.vars.get(1) {
                it.set_var2(v, flat(&opts))?;
            }
            let mut j = k;
            while j < handlers.len() && handlers[j].script == "-" {
                j += 1;
            }
            result = match handlers.get(j) {
                Some(hh) => {
                    let sc = hh.script.clone();
                    it.eval_script(&sc)
                }
                None => Err(TclError::msg(
                    "last non-finally clause must not have a body of \"-\"",
                )),
            };
            break;
        }
    }
    let result = match result {
        Err(TclError::Return { .. }) if code == 2 && handlers.is_empty() => {
            result_from(code, res, &opts)
        }
        other => other,
    };
    if let Some(f) = finally {
        it.eval_script(&f)?;
    }
    result
}

fn cmd_error(_it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 || a.len() > 4 {
        return Err(wrong_args("error message ?errorInfo? ?errorCode?"));
    }
    let info = a.get(2).cloned().unwrap_or_default();
    let code = a.get(3).cloned().unwrap_or_else(|| "NONE".into());
    _it.err_logged = !info.is_empty();
    Err(TclError::Error {
        msg: a[1].clone(),
        info,
        code,
    })
}

fn cmd_throw(_it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 3 {
        return Err(wrong_args("throw type message"));
    }
    if parse_list(&a[1])?.is_empty() {
        return Err(TclError::msg("type must be non-empty list"));
    }
    Err(TclError::with_code(a[2].clone(), a[1].clone()))
}

pub(crate) fn concat_args(a: &[String]) -> String {
    if a.len() == 1 {
        return a[0].clone();
    }
    super::strings::concat(a)
}

fn cmd_eval(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("eval arg ?arg ...?"));
    }
    let s = concat_args(&a[1..]);
    it.eval_script(&s)
        .map_err(|e| it.frame_info(e, "\"eval\" body"))
}

fn cmd_uplevel(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("uplevel ?level? command ?arg ...?"));
    }
    let mut i = 1;
    let looks_level =
        |s: &str| s.starts_with('#') || s.chars().next().is_some_and(|c| c.is_ascii_digit());
    let target = if a.len() > 2 && looks_level(&a[1]) {
        i = 2;
        it.level_frame(&a[1])
            .ok_or_else(|| TclError::msg(format!("bad level \"{}\"", a[1])))?
    } else {
        it.level_frame("1")
            .ok_or_else(|| TclError::msg("bad level \"1\""))?
    };
    let s = concat_args(&a[i..]);
    let saved = it.cur;
    it.cur = target;
    let r = it.eval_script(&s);
    it.cur = saved;
    r.map_err(|e| it.frame_info(e, "\"uplevel\" body"))
}

fn cmd_upvar(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "upvar ?level? otherVar localVar ?otherVar localVar ...?";
    if a.len() < 3 {
        return Err(wrong_args(usage));
    }
    let mut i = 1;
    let looks_level =
        |s: &str| s.starts_with('#') || s.chars().next().is_some_and(|c| c.is_ascii_digit());
    let target = if (a.len() - 1) % 2 == 1 {
        if !looks_level(&a[1]) {
            return Err(wrong_args(usage));
        }
        i = 2;
        it.level_frame(&a[1])
            .ok_or_else(|| TclError::msg(format!("bad level \"{}\"", a[1])))?
    } else {
        it.level_frame("1")
            .ok_or_else(|| TclError::msg("bad level \"1\""))?
    };
    if a.len() - i < 2 {
        return Err(wrong_args(usage));
    }
    while i + 1 < a.len() {
        it.link_var(target, &a[i], &a[i + 1])?;
        i += 2;
    }
    Ok(String::new())
}

fn in_proc(it: &Interp) -> bool {
    it.frames.get(it.cur).is_some_and(|f| f.locals.is_some())
}

fn cmd_global(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("global varName ?varName ...?"));
    }
    if !in_proc(it) {
        return Ok(String::new());
    }
    for n in &a[1..] {
        let tail = crate::interp::split_qual(n).1.to_string();
        let full = if n.starts_with("::") {
            n.clone()
        } else {
            format!("::{n}")
        };
        it.link_var(0, &full, &tail)?;
    }
    Ok(String::new())
}

fn cmd_variable(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("variable ?name value...? name ?value?"));
    }
    let ns = it.cur_ns();
    let mut i = 1;
    while i < a.len() {
        let name = &a[i];
        if crate::interp::split_array(name).1.is_some() {
            return Err(TclError::msg(format!(
                "can't define \"{name}\": name refers to an element in an array"
            )));
        }
        let full = if name.starts_with("::") {
            name.clone()
        } else {
            crate::interp::join_ns(&ns, name)
        };
        // create the namespace variable
        let saved = it.cur;
        it.cur = 0;
        let r = it.find_link(&full, true);
        it.cur = saved;
        if let Err(why) = r {
            return Err(TclError::msg(format!("can't define \"{name}\": {why}")));
        }
        if in_proc(it) {
            let tail = crate::interp::split_qual(name).1.to_string();
            it.link_var(0, &full, &tail)?;
        }
        if let Some(v) = a.get(i + 1) {
            let saved = it.cur;
            it.cur = 0;
            let r = it.set_var2(&full, v.clone());
            it.cur = saved;
            r?;
        }
        i += 2;
    }
    Ok(String::new())
}

fn cmd_rename(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 3 {
        return Err(wrong_args("rename oldName newName"));
    }
    let Some((full, cmd)) = it.resolve_cmd_raw(&a[1]) else {
        if a[2].is_empty() {
            return Err(TclError::msg(format!(
                "can't delete \"{}\": command doesn't exist",
                a[1]
            )));
        }
        return Err(TclError::msg(format!(
            "can't rename \"{}\": command doesn't exist",
            a[1]
        )));
    };
    if a[2].is_empty() {
        it.delete_cmd(&full);
        return Ok(String::new());
    }
    let (ns, tail) = it.cmd_target(&a[2])?;
    if it.nss.get(&ns).is_some_and(|n| n.cmds.contains_key(&tail)) {
        return Err(TclError::msg(format!(
            "can't rename to \"{}\": command already exists",
            a[2]
        )));
    }
    it.delete_cmd(&full);
    if let Some(n) = it.nss.get_mut(&ns) {
        n.cmds.insert(tail, cmd);
    }
    Ok(String::new())
}

fn cmd_expr(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("expr arg ?arg ...?"));
    }
    let s = if a.len() == 2 {
        a[1].clone()
    } else {
        a[1..].join(" ")
    };
    it.expr(&s)
}

fn cmd_subst(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "subst ?-nobackslashes? ?-nocommands? ?-novariables? string";
    if a.len() < 2 {
        return Err(wrong_args(usage));
    }
    let (mut bs, mut vars, mut cmds) = (true, true, true);
    for o in &a[1..a.len() - 1] {
        match get_index(
            o,
            &["-nobackslashes", "-nocommands", "-novariables"],
            "option",
        )? {
            "-nobackslashes" => bs = false,
            "-nocommands" => cmds = false,
            _ => vars = false,
        }
    }
    let parts = crate::parse::parse_subst(&a[a.len() - 1], bs, vars, cmds)?;
    let mut out = String::new();
    for p in &parts {
        match it.subst_parts(std::slice::from_ref(p)) {
            Ok(s) => out.push_str(&s),
            Err(TclError::Break) => return Ok(out),
            Err(TclError::Continue) => {}
            Err(TclError::Return { value, .. }) => out.push_str(&value),
            Err(e) => return Err(e),
        }
        crate::value::check_size(out.len())?;
    }
    Ok(out)
}

fn cmd_time(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 && a.len() != 3 {
        return Err(wrong_args("time command ?count?"));
    }
    let n = match a.get(2) {
        Some(s) => get_int(s)?,
        None => 1,
    };
    let start = std::time::Instant::now();
    for _ in 0..n.max(0) {
        it.eval_script(&a[1])?;
    }
    let us = start.elapsed().as_secs_f64() * 1e6;
    let per = if n > 0 { us / n as f64 } else { 0.0 };
    Ok(format!(
        "{} microseconds per iteration",
        crate::value::fmt_double(per).trim_end_matches(".0")
    ))
}

fn cmd_apply(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("apply lambdaExpr ?arg ...?"));
    }
    let l = parse_list(&a[1])?;
    if l.len() < 2 || l.len() > 3 {
        return Err(TclError::msg(format!(
            "can't interpret \"{}\" as a lambda expression",
            a[1]
        )));
    }
    let args = parse_args_spec(&l[0])?;
    let ns = match l.get(2) {
        Some(n) => {
            let full = it.abs_ns_name(n);
            it.ensure_ns(&full);
            full
        }
        None => "::".to_string(),
    };
    let p = Rc::new(Proc {
        args,
        body: l[1].clone(),
        ns,
    });
    let mut words = a[1..].to_vec();
    words[0] = a[1].clone();
    let lambda_text = a[1].clone();
    let r = it.call_lambda(&p, &words);
    r.map_err(|e| {
        if let TclError::Error { info, .. } = &e {
            if info.contains("(procedure \"") {
                let name = format!("(procedure \"{}\"", words[0]);
                let fixed = info.replacen(&name, &format!("(lambda term \"{lambda_text}\""), 1);
                if let TclError::Error { msg, code, .. } = e {
                    return TclError::Error {
                        msg,
                        info: fixed,
                        code,
                    };
                }
            }
        }
        e
    })
}

impl Interp {
    pub(crate) fn call_lambda(&mut self, p: &Rc<Proc>, words: &[String]) -> TclResult {
        let tmp = Command::Proc(p.clone());
        // invoke via a temporary command name-free path
        self.call_proc_direct(tmp, words)
    }
}

/// The default `unknown` handler, as Tcl's `library/init.tcl` defines it for a
/// non-interactive interpreter without an auto_load index: the command does not exist.
/// Scripts such as XCircuit's `xcircuit.tcl` rename it and chain to it.
fn cmd_unknown(_: &mut Interp, a: &[String]) -> TclResult {
    let name = a.get(1).map(String::as_str).unwrap_or("");
    Err(TclError::with_code(
        format!("invalid command name \"{name}\""),
        format!("TCL LOOKUP COMMAND {}", crate::list::quote_element(name)),
    ))
}
