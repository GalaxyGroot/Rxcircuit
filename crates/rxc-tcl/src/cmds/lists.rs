// SPDX-License-Identifier: MIT
//! List commands.

use super::{get_index, reg};
use crate::interp::Interp;
use crate::list::{format_list, parse_list};
use crate::value::{check_size, get_double, get_int, parse_index};
use crate::{wrong_args, TclError, TclResult};
use std::cmp::Ordering;

pub(crate) fn register(it: &mut Interp) {
    reg(it, "list", |_, a| Ok(format_list(&a[1..])));
    reg(it, "llength", cmd_llength);
    reg(it, "lindex", cmd_lindex);
    reg(it, "lrange", cmd_lrange);
    reg(it, "lappend", cmd_lappend);
    reg(it, "linsert", cmd_linsert);
    reg(it, "lreplace", cmd_lreplace);
    reg(it, "lsearch", cmd_lsearch);
    reg(it, "lsort", cmd_lsort);
    reg(it, "lassign", cmd_lassign);
    reg(it, "lreverse", cmd_lreverse);
    reg(it, "lrepeat", cmd_lrepeat);
    reg(it, "lset", cmd_lset);
    reg(it, "join", cmd_join);
    reg(it, "split", cmd_split);
}

fn cmd_llength(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("llength list"));
    }
    Ok(parse_list(&a[1])?.len().to_string())
}

/// Resolve a list index against a length (None if out of range).
fn index_in(s: &str, len: usize) -> Result<Option<usize>, TclError> {
    let i = parse_index(s, len)?;
    Ok(if i >= 0 && (i as usize) < len {
        Some(i as usize)
    } else {
        None
    })
}

pub(crate) fn lindex_path(list: &str, idx: &[String]) -> TclResult {
    let mut cur = list.to_string();
    for ix in idx {
        let l = parse_list(&cur)?;
        match index_in(ix, l.len())? {
            Some(i) => cur = l[i].clone(),
            None => return Ok(String::new()),
        }
    }
    Ok(cur)
}

fn cmd_lindex(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("lindex list ?index ...?"));
    }
    if a.len() == 2 {
        return Ok(a[1].clone());
    }
    if a.len() == 3 {
        // a single argument may be a list of indices
        let idx = parse_list(&a[2])?;
        if idx.len() != 1 {
            return lindex_path(&a[1], &idx);
        }
    }
    lindex_path(&a[1], &a[2..])
}

fn cmd_lrange(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 4 {
        return Err(wrong_args("lrange list first last"));
    }
    let l = parse_list(&a[1])?;
    let n = l.len();
    let first = parse_index(&a[2], n)?.max(0);
    let last = parse_index(&a[3], n)?.min(n as i64 - 1);
    if first > last || n == 0 {
        return Ok(String::new());
    }
    Ok(format_list(&l[first as usize..=last as usize]))
}

fn cmd_lappend(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("lappend varName ?value ...?"));
    }
    let cur = if it.var_exists(&a[1]) {
        it.get_var2(&a[1])?
    } else {
        String::new()
    };
    if a.len() == 2 {
        parse_list(&cur)?;
        return it.set_var2(&a[1], cur);
    }
    let mut l = parse_list(&cur)?;
    l.extend_from_slice(&a[2..]);
    let s = format_list(&l);
    check_size(s.len())?;
    it.set_var2(&a[1], s)
}

fn cmd_linsert(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 3 {
        return Err(wrong_args("linsert list index ?element ...?"));
    }
    let mut l = parse_list(&a[1])?;
    let n = l.len();
    let i = parse_index(&a[2], n + 1)?;
    let i = i.clamp(0, n as i64) as usize;
    let tail = l.split_off(i);
    l.extend_from_slice(&a[3..]);
    l.extend(tail);
    Ok(format_list(&l))
}

fn cmd_lreplace(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 4 {
        return Err(wrong_args("lreplace list first last ?element ...?"));
    }
    let mut l = parse_list(&a[1])?;
    let n = l.len() as i64;
    let first = parse_index(&a[2], n as usize)?.clamp(0, n);
    let last = parse_index(&a[3], n as usize)?.min(n - 1);
    let first = first as usize;
    let count = if last < first as i64 {
        0
    } else {
        (last - first as i64 + 1) as usize
    };
    let tail = l.split_off(first);
    let mut out = l;
    out.extend_from_slice(&a[4..]);
    out.extend(tail.into_iter().skip(count));
    Ok(format_list(&out))
}

#[derive(Clone, Copy, PartialEq)]
enum SortType {
    Ascii,
    Dictionary,
    Integer,
    Real,
}

/// Tcl's DictionaryCompare.
pub(crate) fn dict_compare(a: &str, b: &str) -> Ordering {
    let l: Vec<char> = a.chars().collect();
    let r: Vec<char> = b.chars().collect();
    let at = |v: &Vec<char>, i: usize| v.get(i).copied().unwrap_or('\0');
    let (mut i, mut j) = (0usize, 0usize);
    let mut secondary: i64 = 0;
    let diff: i64;
    loop {
        if at(&r, j).is_ascii_digit() && at(&l, i).is_ascii_digit() {
            let mut zeros: i64 = 0;
            while at(&r, j) == '0' && at(&r, j + 1).is_ascii_digit() {
                j += 1;
                zeros -= 1;
            }
            while at(&l, i) == '0' && at(&l, i + 1).is_ascii_digit() {
                i += 1;
                zeros += 1;
            }
            if secondary == 0 {
                secondary = zeros;
            }
            let mut d: i64 = 0;
            loop {
                if d == 0 {
                    d = at(&l, i) as i64 - at(&r, j) as i64;
                }
                i += 1;
                j += 1;
                if !at(&r, j).is_ascii_digit() {
                    if at(&l, i).is_ascii_digit() {
                        return Ordering::Greater;
                    }
                    if d != 0 {
                        return d.cmp(&0);
                    }
                    break;
                } else if !at(&l, i).is_ascii_digit() {
                    return Ordering::Less;
                }
            }
            continue;
        }
        let (cl, cr) = (at(&l, i), at(&r, j));
        if cl == '\0' || cr == '\0' {
            diff = cl as i64 - cr as i64;
            break;
        }
        i += 1;
        j += 1;
        let ll = cl.to_lowercase().next().unwrap_or(cl);
        let lr = cr.to_lowercase().next().unwrap_or(cr);
        let d = ll as i64 - lr as i64;
        if d != 0 {
            return d.cmp(&0);
        }
        if secondary == 0 {
            if cl.is_uppercase() && cr.is_lowercase() {
                secondary = -1;
            } else if cr.is_uppercase() && cl.is_lowercase() {
                secondary = 1;
            }
        }
    }
    let d = if diff == 0 { secondary } else { diff };
    d.cmp(&0)
}

fn sort_key(s: &str, idx: &[String]) -> TclResult {
    if idx.is_empty() {
        return Ok(s.to_string());
    }
    let l = parse_list(s)?;
    let mut cur = s.to_string();
    let _ = l;
    for ix in idx {
        let l = parse_list(&cur)?;
        match index_in(ix, l.len())? {
            Some(i) => cur = l[i].clone(),
            None => {
                return Err(TclError::msg(format!(
                    "element {ix} missing from sublist \"{s}\""
                )))
            }
        }
    }
    Ok(cur)
}

fn compare_typed(t: SortType, nocase: bool, a: &str, b: &str) -> Result<Ordering, TclError> {
    Ok(match t {
        SortType::Ascii => {
            if nocase {
                a.to_lowercase().cmp(&b.to_lowercase())
            } else {
                a.cmp(b)
            }
        }
        SortType::Dictionary => dict_compare(a, b),
        SortType::Integer => get_int(a)?.cmp(&get_int(b)?),
        SortType::Real => {
            let (x, y) = (get_double(a)?, get_double(b)?);
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
    })
}

/// Stable merge sort with a fallible comparator.
fn merge_sort<T: Clone, F>(v: Vec<T>, cmp: &mut F) -> Result<Vec<T>, TclError>
where
    F: FnMut(&T, &T) -> Result<Ordering, TclError>,
{
    if v.len() <= 1 {
        return Ok(v);
    }
    let mut runs: Vec<Vec<T>> = v.into_iter().map(|x| vec![x]).collect();
    while runs.len() > 1 {
        let mut next = Vec::with_capacity(runs.len().div_ceil(2));
        let mut it = runs.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                None => next.push(a),
                Some(b) => {
                    let mut out = Vec::with_capacity(a.len() + b.len());
                    let mut ai = a.into_iter().peekable();
                    let mut bi = b.into_iter().peekable();
                    loop {
                        match (ai.peek(), bi.peek()) {
                            (Some(x), Some(y)) => {
                                if cmp(x, y)? == Ordering::Greater {
                                    if let Some(y) = bi.next() {
                                        out.push(y);
                                    }
                                } else if let Some(x) = ai.next() {
                                    out.push(x);
                                }
                            }
                            (Some(_), None) => out.extend(ai.by_ref()),
                            (None, Some(_)) => out.extend(bi.by_ref()),
                            (None, None) => break,
                        }
                    }
                    next.push(out);
                }
            }
        }
        runs = next;
    }
    Ok(runs.pop().unwrap_or_default())
}

fn cmd_lsort(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("lsort ?-option value ...? list"));
    }
    let opts = [
        "-ascii",
        "-command",
        "-decreasing",
        "-dictionary",
        "-increasing",
        "-index",
        "-indices",
        "-integer",
        "-nocase",
        "-real",
        "-stride",
        "-unique",
    ];
    let mut t = SortType::Ascii;
    let mut dec = false;
    let mut nocase = false;
    let mut unique = false;
    let mut indices = false;
    let mut command: Option<String> = None;
    let mut index: Vec<String> = Vec::new();
    let mut stride = 1usize;
    let mut i = 1;
    while i < a.len() - 1 {
        let o = get_index(&a[i], &opts, "option")?;
        match o {
            "-ascii" => t = SortType::Ascii,
            "-dictionary" => t = SortType::Dictionary,
            "-integer" => t = SortType::Integer,
            "-real" => t = SortType::Real,
            "-decreasing" => dec = true,
            "-increasing" => dec = false,
            "-nocase" => nocase = true,
            "-unique" => unique = true,
            "-indices" => indices = true,
            "-command" | "-index" | "-stride" => {
                i += 1;
                if i >= a.len() - 1 {
                    return Err(TclError::msg(format!(
                        "\"{o}\" option must be followed by {}",
                        match o {
                            "-command" => "comparison command",
                            "-index" => "list index",
                            _ => "stride length",
                        }
                    )));
                }
                match o {
                    "-command" => command = Some(a[i].clone()),
                    "-index" => index = parse_list(&a[i])?,
                    _ => {
                        let s = get_int(&a[i])?;
                        if s < 2 {
                            return Err(TclError::msg("stride length must be at least 2"));
                        }
                        stride = s as usize;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    let list = parse_list(&a[a.len() - 1])?;
    // group by stride
    let groups: Vec<Vec<String>> = if stride > 1 {
        if list.len() % stride != 0 {
            return Err(TclError::msg(
                "list size must be a multiple of the stride length",
            ));
        }
        list.chunks(stride).map(|c| c.to_vec()).collect()
    } else {
        list.into_iter().map(|x| vec![x]).collect()
    };
    let mut items: Vec<(usize, String, Vec<String>)> = Vec::with_capacity(groups.len());
    for (k, g) in groups.into_iter().enumerate() {
        let key = if stride > 1 {
            if index.is_empty() {
                g[0].clone()
            } else {
                let first = parse_index(&index[0], stride)?;
                if first < 0 || first as usize >= stride {
                    return Err(TclError::msg("when used with \"-stride\", the leading \"-index\" value must be within the group"));
                }
                let e = g[first as usize].clone();
                sort_key(&e, &index[1..])?
            }
        } else {
            sort_key(&g[0], &index)?
        };
        items.push((k, key, g));
    }
    let mut cmp = |x: &(usize, String, Vec<String>),
                   y: &(usize, String, Vec<String>)|
     -> Result<Ordering, TclError> {
        let o = match &command {
            Some(c) => {
                let script = format!("{} {}", c, format_list(&[x.1.as_str(), y.1.as_str()]));
                let r = it.eval_script(&script)?;
                let n = get_int(&r)
                    .map_err(|_| TclError::msg("-compare command returned non-integer result"))?;
                n.cmp(&0)
            }
            None => compare_typed(t, nocase, &x.1, &y.1)?,
        };
        Ok(if dec { o.reverse() } else { o })
    };
    let sorted = merge_sort(items, &mut cmp)?;
    let sorted = if unique {
        let mut out: Vec<(usize, String, Vec<String>)> = Vec::new();
        for x in sorted {
            if let Some(last) = out.last() {
                if cmp(last, &x)? == Ordering::Equal {
                    let l = out.len() - 1;
                    out[l] = x;
                    continue;
                }
            }
            out.push(x);
        }
        out
    } else {
        sorted
    };
    if indices {
        let v: Vec<String> = sorted.iter().map(|x| x.0.to_string()).collect();
        return Ok(format_list(&v));
    }
    let v: Vec<String> = sorted.into_iter().flat_map(|x| x.2).collect();
    Ok(format_list(&v))
}

fn cmd_lsearch(_it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 3 {
        return Err(wrong_args("lsearch ?-option value ...? list pattern"));
    }
    let opts = [
        "-all",
        "-ascii",
        "-bisect",
        "-decreasing",
        "-dictionary",
        "-exact",
        "-glob",
        "-increasing",
        "-index",
        "-inline",
        "-integer",
        "-nocase",
        "-not",
        "-real",
        "-regexp",
        "-sorted",
        "-start",
        "-subindices",
    ];
    let mut mode = "-glob";
    let mut all = false;
    let mut inline = false;
    let mut not = false;
    let mut nocase = false;
    let mut sorted = false;
    let mut bisect = false;
    let mut dec = false;
    let mut subindices = false;
    let mut t = SortType::Ascii;
    let mut start: Option<String> = None;
    let mut index: Vec<String> = Vec::new();
    let mut i = 1;
    while i < a.len() - 2 {
        let o = get_index(&a[i], &opts, "option")?;
        match o {
            "-all" => all = true,
            "-inline" => inline = true,
            "-not" => not = true,
            "-nocase" => nocase = true,
            "-exact" | "-glob" | "-regexp" => mode = o,
            "-sorted" => sorted = true,
            "-bisect" => {
                bisect = true;
                sorted = true;
            }
            "-decreasing" => dec = true,
            "-increasing" => dec = false,
            "-ascii" => t = SortType::Ascii,
            "-dictionary" => t = SortType::Dictionary,
            "-integer" => t = SortType::Integer,
            "-real" => t = SortType::Real,
            "-subindices" => subindices = true,
            "-start" | "-index" => {
                i += 1;
                if i >= a.len() - 2 {
                    return Err(TclError::msg(format!(
                        "missing {} argument",
                        if o == "-start" {
                            "starting index"
                        } else {
                            "index list"
                        }
                    )));
                }
                if o == "-start" {
                    start = Some(a[i].clone());
                } else {
                    index = parse_list(&a[i])?;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if sorted && mode == "-glob" {
        mode = "-exact";
    }
    let list = parse_list(&a[a.len() - 2])?;
    let pat = &a[a.len() - 1];
    let start = match &start {
        Some(s) => parse_index(s, list.len())?.max(0) as usize,
        None => 0,
    };
    let re = if mode == "-regexp" {
        Some(crate::regex::Regex::new(
            pat,
            crate::regex::Flags {
                nocase,
                ..Default::default()
            },
        )?)
    } else {
        None
    };
    if bisect {
        // last index whose element is <= pattern (>= for decreasing)
        let mut best: i64 = -1;
        for (k, e) in list.iter().enumerate() {
            let key = sort_key(e, &index)?;
            let o = compare_typed(t, nocase, &key, pat)?;
            let ok = if dec {
                o != Ordering::Less
            } else {
                o != Ordering::Greater
            };
            if ok {
                best = k as i64;
            } else {
                break;
            }
        }
        return Ok(best.to_string());
    }
    let mut hits: Vec<String> = Vec::new();
    for (k, e) in list.iter().enumerate().skip(start) {
        let key = sort_key(e, &index)?;
        let m = match mode {
            "-exact" => {
                if t == SortType::Ascii || t == SortType::Dictionary {
                    if nocase {
                        key.to_lowercase() == pat.to_lowercase()
                    } else {
                        key == *pat
                    }
                } else {
                    compare_typed(t, nocase, &key, pat)? == Ordering::Equal
                }
            }
            "-glob" => crate::glob::glob_match(pat, &key, nocase),
            _ => match &re {
                Some(r) => r.is_match(&key)?,
                None => false,
            },
        };
        if m != not {
            let item = if inline {
                if subindices && !index.is_empty() {
                    key
                } else {
                    e.clone()
                }
            } else if subindices && !index.is_empty() {
                let mut v = vec![k.to_string()];
                v.extend(index.iter().cloned());
                format_list(&v)
            } else {
                k.to_string()
            };
            if !all {
                return Ok(item);
            }
            hits.push(item);
        }
    }
    if all {
        Ok(format_list(&hits))
    } else if inline {
        Ok(String::new())
    } else {
        Ok("-1".into())
    }
}

fn cmd_lassign(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("lassign list ?varName ...?"));
    }
    let l = parse_list(&a[1])?;
    for (k, v) in a[2..].iter().enumerate() {
        it.set_var2(v, l.get(k).cloned().unwrap_or_default())?;
    }
    let n = a.len() - 2;
    Ok(if l.len() > n {
        format_list(&l[n..])
    } else {
        String::new()
    })
}

fn cmd_lreverse(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 {
        return Err(wrong_args("lreverse list"));
    }
    let mut l = parse_list(&a[1])?;
    l.reverse();
    Ok(format_list(&l))
}

fn cmd_lrepeat(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("lrepeat count ?value ...?"));
    }
    let n = get_int(&a[1])?;
    if n < 0 {
        return Err(TclError::msg(format!(
            "bad count \"{}\": must be integer >= 0",
            a[1]
        )));
    }
    let each: usize = a[2..].iter().map(|s| s.len() + 3).sum();
    check_size((n as usize).saturating_mul(each))?;
    let mut v = Vec::new();
    for _ in 0..n {
        v.extend_from_slice(&a[2..]);
    }
    Ok(format_list(&v))
}

fn lset_rec(list: &str, idx: &[String], val: &str) -> TclResult {
    let Some((first, rest)) = idx.split_first() else {
        return Ok(val.to_string());
    };
    let mut l = parse_list(list)?;
    let i = parse_index(first, l.len())?;
    if i < 0 || i as usize > l.len() || (i as usize == l.len() && !rest.is_empty() && false) {
        return Err(TclError::msg("list index out of range"));
    }
    let i = i as usize;
    if i == l.len() {
        if !rest.is_empty() {
            l.push(lset_rec("", rest, val)?);
        } else {
            l.push(val.to_string());
        }
    } else {
        let nv = lset_rec(&l[i], rest, val)?;
        l[i] = nv;
    }
    Ok(format_list(&l))
}

fn cmd_lset(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 3 {
        return Err(wrong_args("lset listVar ?index? ?index ...? value"));
    }
    let cur = it.get_var2(&a[1])?;
    let val = &a[a.len() - 1];
    let idx: Vec<String> = if a.len() == 4 {
        parse_list(&a[2])?
    } else {
        a[2..a.len() - 1].to_vec()
    };
    if idx.is_empty() {
        return it.set_var2(&a[1], val.clone());
    }
    let nv = lset_rec(&cur, &idx, val)?;
    it.set_var2(&a[1], nv)
}

fn cmd_join(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 && a.len() != 3 {
        return Err(wrong_args("join list ?joinString?"));
    }
    let l = parse_list(&a[1])?;
    let sep = a.get(2).map(|s| s.as_str()).unwrap_or(" ");
    let total: usize = l.iter().map(|s| s.len() + sep.len()).sum();
    check_size(total)?;
    Ok(l.join(sep))
}

fn cmd_split(_: &mut Interp, a: &[String]) -> TclResult {
    if a.len() != 2 && a.len() != 3 {
        return Err(wrong_args("split string ?splitChars?"));
    }
    let s = &a[1];
    let chars: Vec<char> = a
        .get(2)
        .map(|c| c.chars().collect())
        .unwrap_or_else(|| vec![' ', '\t', '\n', '\r']);
    if s.is_empty() {
        return Ok(String::new());
    }
    let parts: Vec<String> = if chars.is_empty() {
        s.chars().map(|c| c.to_string()).collect()
    } else {
        s.split(|c: char| chars.contains(&c))
            .map(|x| x.to_string())
            .collect()
    };
    Ok(format_list(&parts))
}
