// SPDX-License-Identifier: MIT
//! `dict`.

use super::{get_index, reg};
use crate::interp::Interp;
use crate::list::{format_list, parse_list};
use crate::value::get_int;
use crate::{wrong_args, TclError, TclResult};

pub(crate) type Dict = Vec<(String, String)>;

pub(crate) fn parse_dict(s: &str) -> Result<Dict, TclError> {
    let l = parse_list(s)?;
    if l.len() % 2 != 0 {
        return Err(TclError::with_code(
            "missing value to go with key",
            "TCL VALUE DICTIONARY",
        ));
    }
    let mut d: Dict = Vec::with_capacity(l.len() / 2);
    let mut it = l.into_iter();
    while let (Some(k), Some(v)) = (it.next(), it.next()) {
        dset(&mut d, k, v);
    }
    Ok(d)
}

pub(crate) fn dget<'a>(d: &'a Dict, k: &str) -> Option<&'a String> {
    d.iter().find(|(a, _)| a == k).map(|(_, v)| v)
}

pub(crate) fn dset(d: &mut Dict, k: String, v: String) {
    if let Some(e) = d.iter_mut().find(|(a, _)| *a == k) {
        e.1 = v;
    } else {
        d.push((k, v));
    }
}

pub(crate) fn fmt_dict(d: &Dict) -> String {
    let v: Vec<&str> = d
        .iter()
        .flat_map(|(a, b)| [a.as_str(), b.as_str()])
        .collect();
    format_list(&v)
}

fn not_known(k: &str) -> TclError {
    TclError::with_code(
        format!("key \"{k}\" not known in dictionary"),
        format!("TCL LOOKUP DICT {}", crate::list::quote_element(k)),
    )
}

pub(crate) fn register(it: &mut Interp) {
    reg(it, "dict", cmd_dict);
}

const SUBS: &[&str] = &[
    "append", "create", "exists", "filter", "for", "get", "incr", "info", "keys", "lappend", "map",
    "merge", "remove", "replace", "set", "size", "unset", "update", "values", "with",
];

fn set_path(d: &str, keys: &[String], val: &str) -> TclResult {
    let mut dd = parse_dict(d)?;
    let Some((k, rest)) = keys.split_first() else {
        return Ok(val.to_string());
    };
    if rest.is_empty() {
        dset(&mut dd, k.clone(), val.to_string());
    } else {
        let inner = dget(&dd, k).cloned().unwrap_or_default();
        let nv = set_path(&inner, rest, val)?;
        dset(&mut dd, k.clone(), nv);
    }
    Ok(fmt_dict(&dd))
}

fn unset_path(d: &str, keys: &[String]) -> TclResult {
    let mut dd = parse_dict(d)?;
    let Some((k, rest)) = keys.split_first() else {
        return Ok(d.to_string());
    };
    if rest.is_empty() {
        dd.retain(|(a, _)| a != k);
    } else {
        let inner = dget(&dd, k).cloned().ok_or_else(|| not_known(k))?;
        let nv = unset_path(&inner, rest)?;
        dset(&mut dd, k.clone(), nv);
    }
    Ok(fmt_dict(&dd))
}

fn get_path(d: &str, keys: &[String]) -> TclResult {
    let mut cur = d.to_string();
    for k in keys {
        let dd = parse_dict(&cur)?;
        cur = dget(&dd, k).cloned().ok_or_else(|| not_known(k))?;
    }
    Ok(cur)
}

fn var_or_empty(it: &mut Interp, name: &str) -> TclResult {
    if it.var_exists(name) {
        it.get_var2(name)
    } else {
        Ok(String::new())
    }
}

fn two_vars(spec: &str, what: &str) -> Result<(String, String), TclError> {
    let v = parse_list(spec)?;
    if v.len() != 2 {
        return Err(TclError::msg(format!(
            "must have exactly two variable names{what}"
        )));
    }
    Ok((v[0].clone(), v[1].clone()))
}

fn cmd_dict(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("dict subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let args = &a[2..];
    let w = |u: &str| wrong_args(&format!("dict {sub} {u}"));
    match sub {
        "create" => {
            if args.len() % 2 != 0 {
                return Err(w("?key value ...?"));
            }
            let mut d = Dict::new();
            for p in args.chunks(2) {
                dset(&mut d, p[0].clone(), p[1].clone());
            }
            Ok(fmt_dict(&d))
        }
        "get" => {
            if args.is_empty() {
                return Err(w("dictionary ?key ...?"));
            }
            if args.len() == 1 {
                return Ok(fmt_dict(&parse_dict(&args[0])?));
            }
            get_path(&args[0], &args[1..])
        }
        "getdef" | "getwithdefault" => {
            if args.len() < 3 {
                return Err(w("dictionary ?key ...? key default"));
            }
            let keys = &args[1..args.len() - 1];
            match get_path(&args[0], keys) {
                Ok(v) => Ok(v),
                Err(_) => Ok(args[args.len() - 1].clone()),
            }
        }
        "exists" => {
            if args.len() < 2 {
                return Err(w("dictionary key ?key ...?"));
            }
            Ok(if get_path(&args[0], &args[1..]).is_ok() {
                "1"
            } else {
                "0"
            }
            .into())
        }
        "set" => {
            if args.len() < 3 {
                return Err(w("dictVarName key ?key ...? value"));
            }
            let cur = var_or_empty(it, &args[0])?;
            let nv = set_path(&cur, &args[1..args.len() - 1], &args[args.len() - 1])?;
            it.set_var2(&args[0], nv)
        }
        "unset" => {
            if args.len() < 2 {
                return Err(w("dictVarName key ?key ...?"));
            }
            let cur = var_or_empty(it, &args[0])?;
            let nv = unset_path(&cur, &args[1..])?;
            it.set_var2(&args[0], nv)
        }
        "keys" | "values" => {
            if args.is_empty() || args.len() > 2 {
                return Err(w(&format!("dictionary ?{}?", "pattern")));
            }
            let d = parse_dict(&args[0])?;
            let v: Vec<&String> = d
                .iter()
                .map(|(k, v)| if sub == "keys" { k } else { v })
                .filter(|x| {
                    args.get(1)
                        .is_none_or(|p| crate::glob::glob_match(p, x, false))
                })
                .collect();
            Ok(format_list(
                &v.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
            ))
        }
        "size" => {
            if args.len() != 1 {
                return Err(w("dictionary"));
            }
            Ok(parse_dict(&args[0])?.len().to_string())
        }
        "info" => {
            if args.len() != 1 {
                return Err(w("dictionary"));
            }
            let n = parse_dict(&args[0])?.len();
            Ok(format!("{n} entries in table, 4 buckets"))
        }
        "append" | "lappend" => {
            if args.len() < 2 {
                return Err(w("dictVarName key ?value ...?"));
            }
            let cur = var_or_empty(it, &args[0])?;
            let mut d = parse_dict(&cur)?;
            let old = dget(&d, &args[1]).cloned().unwrap_or_default();
            let nv = if sub == "append" {
                let mut s = old;
                for x in &args[2..] {
                    s.push_str(x);
                }
                crate::value::check_size(s.len())?;
                s
            } else {
                let mut l = parse_list(&old)?;
                l.extend_from_slice(&args[2..]);
                format_list(&l)
            };
            dset(&mut d, args[1].clone(), nv);
            it.set_var2(&args[0], fmt_dict(&d))
        }
        "incr" => {
            if args.len() < 2 || args.len() > 3 {
                return Err(w("dictVarName key ?increment?"));
            }
            let cur = var_or_empty(it, &args[0])?;
            let mut d = parse_dict(&cur)?;
            let by = match args.get(2) {
                Some(s) => get_int(s)?,
                None => 1,
            };
            let old = match dget(&d, &args[1]) {
                Some(v) => get_int(v)?,
                None => 0,
            };
            dset(&mut d, args[1].clone(), old.wrapping_add(by).to_string());
            it.set_var2(&args[0], fmt_dict(&d))
        }
        "merge" => {
            let mut d = Dict::new();
            for x in args {
                for (k, v) in parse_dict(x)? {
                    dset(&mut d, k, v);
                }
            }
            Ok(fmt_dict(&d))
        }
        "remove" => {
            if args.is_empty() {
                return Err(w("dictionary ?key ...?"));
            }
            let mut d = parse_dict(&args[0])?;
            d.retain(|(k, _)| !args[1..].contains(k));
            Ok(fmt_dict(&d))
        }
        "replace" => {
            if args.is_empty() || args.len() % 2 == 0 {
                return Err(w("dictionary ?key value ...?"));
            }
            let mut d = parse_dict(&args[0])?;
            for p in args[1..].chunks(2) {
                dset(&mut d, p[0].clone(), p[1].clone());
            }
            Ok(fmt_dict(&d))
        }
        "for" | "map" => {
            if args.len() != 3 {
                return Err(w("{keyVarName valueVarName} dictionary script"));
            }
            let (kv, vv) = two_vars(&args[0], "")?;
            let d = parse_dict(&args[1])?;
            let mut out = Dict::new();
            for (k, v) in d {
                it.set_var2(&kv, k.clone())?;
                it.set_var2(&vv, v)?;
                match it.eval_script(&args[2]) {
                    Ok(r) => {
                        if sub == "map" {
                            dset(&mut out, k, r);
                        }
                    }
                    Err(TclError::Continue) => {}
                    Err(TclError::Break) => break,
                    Err(e) => return Err(it.frame_info(e, &format!("\"dict {sub}\" body"))),
                }
            }
            Ok(if sub == "map" {
                fmt_dict(&out)
            } else {
                String::new()
            })
        }
        "filter" => {
            if args.len() < 2 {
                return Err(w("dictionary filterType ?arg ...?"));
            }
            let d = parse_dict(&args[0])?;
            let ft = get_index(&args[1], &["key", "script", "value"], "filterType")?;
            let mut out = Dict::new();
            match ft {
                "key" | "value" => {
                    for (k, v) in d {
                        let x = if ft == "key" { &k } else { &v };
                        if args[2..]
                            .iter()
                            .any(|p| crate::glob::glob_match(p, x, false))
                        {
                            out.push((k, v));
                        }
                    }
                }
                _ => {
                    if args.len() != 4 {
                        return Err(wrong_args(
                            "dict filter dictionary script {keyVarName valueVarName} filterScript",
                        ));
                    }
                    let (kv, vv) = two_vars(&args[2], "")?;
                    for (k, v) in d {
                        it.set_var2(&kv, k.clone())?;
                        it.set_var2(&vv, v.clone())?;
                        match it.eval_script(&args[3]) {
                            Ok(r) => {
                                if crate::value::get_bool(&r)? {
                                    out.push((k, v));
                                }
                            }
                            Err(TclError::Continue) => {}
                            Err(TclError::Break) => break,
                            Err(e) => return Err(e),
                        }
                    }
                }
            }
            Ok(fmt_dict(&out))
        }
        "update" => {
            if args.len() < 4 || args.len() % 2 != 0 {
                return Err(w("dictVarName key varName ?key varName ...? script"));
            }
            let dv = &args[0];
            let cur = it.get_var2(dv)?;
            let d = parse_dict(&cur)?;
            let pairs: Vec<(String, String)> = args[1..args.len() - 1]
                .chunks(2)
                .map(|p| (p[0].clone(), p[1].clone()))
                .collect();
            for (k, v) in &pairs {
                match dget(&d, k) {
                    Some(x) => {
                        it.set_var2(v, x.clone())?;
                    }
                    None => {
                        it.unset_var2(v, false)?;
                    }
                }
            }
            let r = it.eval_script(&args[args.len() - 1]);
            if it.var_exists(dv) {
                let cur = it.get_var2(dv)?;
                let mut d = parse_dict(&cur)?;
                for (k, v) in &pairs {
                    if it.var_exists(v) {
                        let x = it.get_var2(v)?;
                        dset(&mut d, k.clone(), x);
                    } else {
                        d.retain(|(a, _)| a != k);
                    }
                }
                it.set_var2(dv, fmt_dict(&d))?;
            }
            r
        }
        "with" => {
            if args.len() < 2 {
                return Err(w("dictVarName ?key ...? script"));
            }
            let dv = &args[0];
            let keys = &args[1..args.len() - 1];
            let cur = it.get_var2(dv)?;
            let inner = get_path(&cur, keys)?;
            let d = parse_dict(&inner)?;
            for (k, v) in &d {
                it.set_var2(k, v.clone())?;
            }
            let r = it.eval_script(&args[args.len() - 1]);
            if it.var_exists(dv) {
                let cur = it.get_var2(dv)?;
                let inner = get_path(&cur, keys).unwrap_or_default();
                let mut nd = parse_dict(&inner)?;
                for (k, _) in &d {
                    if it.var_exists(k) {
                        let x = it.get_var2(k)?;
                        dset(&mut nd, k.clone(), x);
                    } else {
                        nd.retain(|(a, _)| a != k);
                    }
                }
                let nv = if keys.is_empty() {
                    fmt_dict(&nd)
                } else {
                    set_path(&cur, keys, &fmt_dict(&nd))?
                };
                it.set_var2(dv, nv)?;
            }
            r
        }
        _ => Err(TclError::msg("unknown dict subcommand")),
    }
}
