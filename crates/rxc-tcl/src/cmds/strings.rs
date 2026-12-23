// SPDX-License-Identifier: MIT
//! `string`, `concat`, `format`, `scan`, `regexp`, `regsub`, `array`.

use super::{get_index, reg};
use crate::interp::{Interp, VarVal};
use crate::list::{format_list, parse_list};
use crate::regex::{Captures, Flags, Regex};
use crate::value::{
    check_size, get_int, is_space, parse_bool, parse_double, parse_index, parse_int,
};
use crate::{wrong_args, TclError, TclResult};

pub(crate) fn register(it: &mut Interp) {
    reg(it, "string", cmd_string);
    reg(it, "concat", |_, a| Ok(concat(&a[1..])));
    reg(it, "format", |_, a| {
        if a.len() < 2 {
            return Err(wrong_args("format formatString ?arg ...?"));
        }
        crate::format::format(&a[1], &a[2..])
    });
    reg(it, "scan", cmd_scan);
    reg(it, "regexp", cmd_regexp);
    reg(it, "regsub", cmd_regsub);
    reg(it, "array", cmd_array);
}

/// `concat`: trim each argument and join non-empty ones with spaces.
pub(crate) fn concat(a: &[String]) -> String {
    let parts: Vec<&str> = a
        .iter()
        .map(|s| s.trim_matches(is_space))
        .filter(|s| !s.is_empty())
        .collect();
    parts.join(" ")
}

const STRING_SUBS: &[&str] = &[
    "bytelength",
    "cat",
    "compare",
    "equal",
    "first",
    "index",
    "is",
    "last",
    "length",
    "map",
    "match",
    "range",
    "repeat",
    "replace",
    "reverse",
    "tolower",
    "totitle",
    "toupper",
    "trim",
    "trimleft",
    "trimright",
    "wordend",
    "wordstart",
];

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

fn is_wordchar(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\u{203f}' || c == '\u{2040}'
}

fn default_trim(c: char) -> bool {
    c.is_whitespace() || c == '\0'
}

fn cmd_string(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 2 {
        return Err(wrong_args("string subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], STRING_SUBS, "subcommand")?;
    let args = &a[2..];
    let w = |u: &str| wrong_args(&format!("string {sub} {u}"));
    match sub {
        "length" => {
            if args.len() != 1 {
                return Err(w("string"));
            }
            Ok(args[0].chars().count().to_string())
        }
        "bytelength" => {
            if args.len() != 1 {
                return Err(w("string"));
            }
            Ok(args[0].len().to_string())
        }
        "cat" => {
            let s: String = args.concat();
            check_size(s.len())?;
            Ok(s)
        }
        "index" => {
            if args.len() != 2 {
                return Err(w("string charIndex"));
            }
            let c = chars(&args[0]);
            let i = parse_index(&args[1], c.len())?;
            Ok(if i >= 0 {
                c.get(i as usize).map(|c| c.to_string()).unwrap_or_default()
            } else {
                String::new()
            })
        }
        "range" => {
            if args.len() != 3 {
                return Err(w("string first last"));
            }
            let c = chars(&args[0]);
            let n = c.len() as i64;
            let f = parse_index(&args[1], c.len())?.max(0);
            let l = parse_index(&args[2], c.len())?.min(n - 1);
            if f > l {
                return Ok(String::new());
            }
            Ok(c[f as usize..=l as usize].iter().collect())
        }
        "compare" | "equal" => {
            let mut nocase = false;
            let mut len: Option<i64> = None;
            let mut i = 0;
            while i + 2 < args.len() {
                match get_index(&args[i], &["-length", "-nocase"], "option")? {
                    "-nocase" => nocase = true,
                    _ => {
                        i += 1;
                        if i + 2 >= args.len() {
                            return Err(w("?-nocase? ?-length int? string1 string2"));
                        }
                        len = Some(get_int(&args[i])?);
                    }
                }
                i += 1;
            }
            if args.len() - i != 2 {
                return Err(w("?-nocase? ?-length int? string1 string2"));
            }
            let (mut x, mut y) = (args[i].clone(), args[i + 1].clone());
            if let Some(l) = len {
                if l >= 0 {
                    x = x.chars().take(l as usize).collect();
                    y = y.chars().take(l as usize).collect();
                }
            }
            if nocase {
                x = x.to_lowercase();
                y = y.to_lowercase();
            }
            let o = x.cmp(&y);
            if sub == "equal" {
                Ok(if o.is_eq() { "1" } else { "0" }.into())
            } else {
                Ok(match o {
                    std::cmp::Ordering::Less => "-1",
                    std::cmp::Ordering::Equal => "0",
                    std::cmp::Ordering::Greater => "1",
                }
                .into())
            }
        }
        "first" | "last" => {
            if args.len() != 2 && args.len() != 3 {
                return Err(w(&format!(
                    "needleString haystackString ?{}?",
                    if sub == "first" {
                        "startIndex"
                    } else {
                        "lastIndex"
                    }
                )));
            }
            let n = chars(&args[0]);
            let h = chars(&args[1]);
            if n.is_empty() {
                return Ok("-1".into());
            }
            if sub == "first" {
                let s = match args.get(2) {
                    Some(x) => parse_index(x, h.len())?.max(0) as usize,
                    None => 0,
                };
                let mut k = s;
                while k + n.len() <= h.len() {
                    if h[k..k + n.len()] == n[..] {
                        return Ok(k.to_string());
                    }
                    k += 1;
                }
                Ok("-1".into())
            } else {
                let lim = match args.get(2) {
                    Some(x) => parse_index(x, h.len())?,
                    None => h.len() as i64,
                };
                if h.len() < n.len() {
                    return Ok("-1".into());
                }
                let mut k = (h.len() - n.len()) as i64;
                k = k.min(lim);
                while k >= 0 {
                    let ku = k as usize;
                    if h[ku..ku + n.len()] == n[..] {
                        return Ok(k.to_string());
                    }
                    k -= 1;
                }
                Ok("-1".into())
            }
        }
        "match" => {
            let (nocase, rest) = match args {
                [o, p, s] if o == "-nocase" => (true, [p, s]),
                [p, s] => (false, [p, s]),
                _ => return Err(w("?-nocase? pattern string")),
            };
            Ok(if crate::glob::glob_match(rest[0], rest[1], nocase) {
                "1"
            } else {
                "0"
            }
            .into())
        }
        "map" => {
            let (nocase, map, s) = match args {
                [o, m, s] if o == "-nocase" => (true, m, s),
                [m, s] => (false, m, s),
                _ => return Err(w("?-nocase? charMap string")),
            };
            let m = parse_list(map)?;
            if m.len() % 2 != 0 {
                return Err(TclError::msg("char map list unbalanced"));
            }
            let pairs: Vec<(Vec<char>, &String)> = m
                .chunks(2)
                .map(|p| {
                    (
                        if nocase {
                            chars(&p[0].to_lowercase())
                        } else {
                            chars(&p[0])
                        },
                        &p[1],
                    )
                })
                .collect();
            let src = chars(s);
            let cmpsrc: Vec<char> = if nocase {
                chars(&s.to_lowercase())
            } else {
                src.clone()
            };
            let mut out = String::new();
            let mut i = 0;
            'outer: while i < src.len() {
                for (k, v) in &pairs {
                    if !k.is_empty()
                        && cmpsrc.len() >= i + k.len()
                        && cmpsrc[i..i + k.len()] == k[..]
                    {
                        out.push_str(v);
                        i += k.len();
                        check_size(out.len())?;
                        continue 'outer;
                    }
                }
                out.push(src[i]);
                i += 1;
            }
            Ok(out)
        }
        "repeat" => {
            if args.len() != 2 {
                return Err(w("string count"));
            }
            let n = get_int(&args[1])?;
            if n <= 0 {
                return Ok(String::new());
            }
            check_size(args[0].len().saturating_mul(n as usize))?;
            Ok(args[0].repeat(n as usize))
        }
        "replace" => {
            if args.len() != 3 && args.len() != 4 {
                return Err(w("string first last ?string?"));
            }
            let c = chars(&args[0]);
            let n = c.len() as i64;
            let f = parse_index(&args[1], c.len())?;
            let l = parse_index(&args[2], c.len())?;
            if f > l || f >= n || l < 0 {
                return Ok(args[0].clone());
            }
            let f = f.max(0) as usize;
            let l = l.min(n - 1) as usize;
            let mut out: String = c[..f].iter().collect();
            if let Some(r) = args.get(3) {
                out.push_str(r);
            }
            out.extend(&c[l + 1..]);
            Ok(out)
        }
        "reverse" => {
            if args.len() != 1 {
                return Err(w("string"));
            }
            Ok(args[0].chars().rev().collect())
        }
        "tolower" | "toupper" | "totitle" => {
            if args.is_empty() || args.len() > 3 {
                return Err(w("string ?first? ?last?"));
            }
            let c = chars(&args[0]);
            let n = c.len();
            let f = match args.get(1) {
                Some(x) => parse_index(x, n)?.max(0) as usize,
                None => 0,
            };
            let l = match args.get(2) {
                Some(x) => parse_index(x, n)?.min(n as i64 - 1),
                None => match args.get(1) {
                    Some(_) => f as i64,
                    None => n as i64 - 1,
                },
            };
            if (f as i64) > l || f >= n {
                return Ok(args[0].clone());
            }
            let l = l as usize;
            let mut out: String = c[..f].iter().collect();
            let mid: String = c[f..=l].iter().collect();
            match sub {
                "tolower" => out.push_str(&mid.to_lowercase()),
                "toupper" => out.push_str(&mid.to_uppercase()),
                _ => {
                    let mut it2 = mid.chars();
                    if let Some(first) = it2.next() {
                        let t: String = first.to_uppercase().collect();
                        out.push_str(&t);
                        out.push_str(&it2.as_str().to_lowercase());
                    }
                }
            }
            out.extend(&c[l + 1..]);
            Ok(out)
        }
        "trim" | "trimleft" | "trimright" => {
            if args.is_empty() || args.len() > 2 {
                return Err(w("string ?chars?"));
            }
            let set: Option<Vec<char>> = args.get(1).map(|s| chars(s));
            let f = |c: char| match &set {
                Some(s) => s.contains(&c),
                None => default_trim(c),
            };
            let s = args[0].as_str();
            Ok(match sub {
                "trim" => s.trim_matches(f),
                "trimleft" => s.trim_start_matches(f),
                _ => s.trim_end_matches(f),
            }
            .to_string())
        }
        "wordstart" | "wordend" => {
            if args.len() != 2 {
                return Err(w("string index"));
            }
            let c = chars(&args[0]);
            let n = c.len();
            let i = parse_index(&args[1], n)?;
            if sub == "wordstart" {
                if n == 0 {
                    return Ok("0".into());
                }
                let mut k = i.clamp(0, n as i64 - 1) as usize;
                if is_wordchar(c[k]) {
                    while k > 0 && is_wordchar(c[k - 1]) {
                        k -= 1;
                    }
                }
                Ok(k.to_string())
            } else {
                if i < 0 {
                    return Ok("0".into());
                }
                let mut k = i as usize;
                if k >= n {
                    return Ok(n.to_string());
                }
                if is_wordchar(c[k]) {
                    while k < n && is_wordchar(c[k]) {
                        k += 1;
                    }
                } else {
                    k += 1;
                }
                Ok(k.to_string())
            }
        }
        "is" => string_is(it, args),
        _ => Err(TclError::msg("bad string subcommand")),
    }
}

fn string_is(it: &mut Interp, args: &[String]) -> TclResult {
    const CLASSES: &[&str] = &[
        "alnum",
        "alpha",
        "ascii",
        "control",
        "boolean",
        "digit",
        "double",
        "entier",
        "false",
        "graph",
        "integer",
        "list",
        "lower",
        "print",
        "punct",
        "space",
        "true",
        "upper",
        "wideinteger",
        "wordchar",
        "xdigit",
    ];
    if args.len() < 2 {
        return Err(wrong_args("string is class ?-strict? ?-failindex var? str"));
    }
    let class = get_index(&args[0], CLASSES, "class")?;
    let mut strict = false;
    let mut failvar: Option<String> = None;
    let mut i = 1;
    while i + 1 < args.len() {
        match get_index(&args[i], &["-failindex", "-strict"], "option")? {
            "-strict" => strict = true,
            _ => {
                i += 1;
                if i + 1 >= args.len() {
                    return Err(wrong_args("string is class ?-strict? ?-failindex var? str"));
                }
                failvar = Some(args[i].clone());
            }
        }
        i += 1;
    }
    if i + 1 != args.len() {
        return Err(wrong_args("string is class ?-strict? ?-failindex var? str"));
    }
    let s = &args[i];
    if s.is_empty() {
        let r = !strict;
        if !r {
            if let Some(v) = &failvar {
                it.set_var2(v, "0".into())?;
            }
        }
        return Ok(if r { "1" } else { "0" }.into());
    }
    let pred: Option<fn(char) -> bool> = match class {
        "alnum" => Some(|c| c.is_alphanumeric()),
        "alpha" => Some(|c| c.is_alphabetic()),
        "ascii" => Some(|c| c.is_ascii()),
        "control" => Some(|c| c.is_control()),
        "digit" => Some(|c| c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric())),
        "graph" => Some(|c| !c.is_control() && !c.is_whitespace()),
        "lower" => Some(|c| c.is_lowercase()),
        "print" => Some(|c| !c.is_control()),
        "punct" => Some(|c| {
            c.is_ascii_punctuation()
                || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control())
        }),
        "space" => Some(|c| c.is_whitespace()),
        "upper" => Some(|c| c.is_uppercase()),
        "wordchar" => Some(is_wordchar),
        "xdigit" => Some(|c| c.is_ascii_hexdigit()),
        _ => None,
    };
    let (ok, fail_at) = match pred {
        Some(p) => match s.chars().position(|c| !p(c)) {
            Some(k) => (false, k),
            None => (true, 0),
        },
        None => {
            let ok = match class {
                "boolean" => parse_bool(s).is_some(),
                "true" => parse_bool(s) == Some(true),
                "false" => parse_bool(s) == Some(false),
                "integer" => parse_int(s)
                    .is_some_and(|v| v >= i64::from(i32::MIN) && v <= i64::from(u32::MAX)),
                "wideinteger" => parse_int(s).is_some(),
                "entier" => {
                    let t = s.trim_matches(is_space);
                    let t = t.strip_prefix(['-', '+']).unwrap_or(t);
                    parse_int(s).is_some()
                        || (!t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
                }
                "double" => parse_double(s).is_some(),
                "list" => parse_list(s).is_ok(),
                "dict" => super::dict::parse_dict(s).is_ok(),
                _ => false,
            };
            (ok, 0)
        }
    };
    if !ok {
        if let Some(v) = &failvar {
            it.set_var2(v, fail_at.to_string())?;
        }
    }
    Ok(if ok { "1" } else { "0" }.into())
}

fn cmd_scan(it: &mut Interp, a: &[String]) -> TclResult {
    if a.len() < 3 {
        return Err(wrong_args("scan string format ?varName ...?"));
    }
    let (vals, eof) = crate::format::scan(&a[1], &a[2])?;
    if a.len() == 3 {
        if eof {
            return Ok(String::new());
        }
        let v: Vec<String> = vals.into_iter().map(|x| x.unwrap_or_default()).collect();
        return Ok(format_list(&v));
    }
    let vars = &a[3..];
    if vars.len() != vals.len() {
        return Err(TclError::msg(if vars.len() < vals.len() {
            "different numbers of variable names and field specifiers"
        } else {
            "variable is not assigned by any conversion specifiers"
        }));
    }
    if eof {
        return Ok("-1".into());
    }
    let mut n = 0;
    for (v, x) in vars.iter().zip(vals) {
        if let Some(x) = x {
            it.set_var2(v, x)?;
            n += 1;
        }
    }
    Ok(n.to_string())
}

struct ReOpts {
    flags: Flags,
    all: bool,
    inline: bool,
    indices: bool,
    start: String,
    about: bool,
}

fn re_opts(a: &[String], allowed: &[&str]) -> Result<(ReOpts, usize), TclError> {
    let mut o = ReOpts {
        flags: Flags::default(),
        all: false,
        inline: false,
        indices: false,
        start: "0".into(),
        about: false,
    };
    let mut i = 1;
    while i < a.len() && a[i].starts_with('-') {
        if a[i] == "--" {
            i += 1;
            break;
        }
        let opt = get_index(&a[i], allowed, "option")
            .map_err(|e| TclError::msg(e.message().replacen("bad option", "bad switch", 1)))?;
        match opt {
            "-nocase" => o.flags.nocase = true,
            "-expanded" => o.flags.expanded = true,
            "-line" => {
                o.flags.linestop = true;
                o.flags.lineanchor = true;
            }
            "-linestop" => o.flags.linestop = true,
            "-lineanchor" => o.flags.lineanchor = true,
            "-all" => o.all = true,
            "-inline" => o.inline = true,
            "-indices" => o.indices = true,
            "-about" => o.about = true,
            "-start" => {
                i += 1;
                o.start = a
                    .get(i)
                    .cloned()
                    .ok_or_else(|| TclError::msg("no value given for \"-start\" option"))?;
            }
            _ => {}
        }
        i += 1;
    }
    Ok((o, i))
}

/// Find a match at or after `from`, treating `base` as the start of the string for `^`.
fn find(re: &Regex, text: &[char], from: usize) -> Result<Option<Captures>, TclError> {
    re.find_at(text, from)
}

fn cmd_regexp(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "regexp ?-option ...? exp string ?matchVar? ?subMatchVar ...?";
    let (o, i) = re_opts(
        a,
        &[
            "-about",
            "-all",
            "-expanded",
            "-indices",
            "-inline",
            "-line",
            "-lineanchor",
            "-linestop",
            "-nocase",
            "-start",
            "--",
        ],
    )?;
    if a.len() < i + 2 {
        return Err(wrong_args(usage));
    }
    let re = Regex::new(&a[i], o.flags)?;
    if o.about {
        return Ok(format_list(&[re.ngroups.to_string(), String::new()]));
    }
    let text = chars(&a[i + 1]);
    let vars = &a[i + 2..];
    if o.inline && !vars.is_empty() {
        return Err(TclError::msg(
            "regexp match variables not allowed when using -inline",
        ));
    }
    let mut offset = parse_index(&o.start, text.len())?.clamp(0, text.len() as i64) as usize;
    let mut count = 0usize;
    let mut inline_out: Vec<String> = Vec::new();
    let mut last: Option<Captures> = None;
    loop {
        let m = find(&re, &text, offset)?;
        let Some(caps) = m else { break };
        // with -start, ^ must not match at the offset (Tcl passes REG_NOTBOL)
        count += 1;
        let (s, e) = caps[0].unwrap_or((offset, offset));
        if o.inline {
            let ngroups = if vars.is_empty() {
                caps.len()
            } else {
                vars.len().min(caps.len())
            };
            for g in caps.iter().take(ngroups) {
                inline_out.push(cap_value(&text, *g, o.indices));
            }
        }
        last = Some(caps);
        if !o.all {
            break;
        }
        offset = if e == s { e + 1 } else { e };
        if offset >= text.len() {
            break;
        }
    }
    if o.inline {
        return Ok(format_list(&inline_out));
    }
    if let Some(caps) = &last {
        for (k, v) in vars.iter().enumerate() {
            let val = match caps.get(k) {
                Some(g) => cap_value(&text, *g, o.indices),
                None => {
                    if o.indices {
                        "-1 -1".into()
                    } else {
                        String::new()
                    }
                }
            };
            it.set_var2(v, val)?;
        }
    }
    Ok(if o.all {
        count.to_string()
    } else if count > 0 {
        "1".into()
    } else {
        "0".into()
    })
}

fn cap_value(text: &[char], g: Option<(usize, usize)>, indices: bool) -> String {
    match g {
        Some((s, e)) => {
            if indices {
                format!("{s} {}", e as i64 - 1)
            } else {
                text[s..e].iter().collect()
            }
        }
        None => {
            if indices {
                "-1 -1".into()
            } else {
                String::new()
            }
        }
    }
}

fn cmd_regsub(it: &mut Interp, a: &[String]) -> TclResult {
    let usage = "regsub ?-option ...? exp string subSpec ?varName?";
    let (o, i) = re_opts(
        a,
        &[
            "-all",
            "-expanded",
            "-line",
            "-lineanchor",
            "-linestop",
            "-nocase",
            "-start",
            "--",
        ],
    )?;
    if a.len() < i + 3 || a.len() > i + 4 {
        return Err(wrong_args(usage));
    }
    let re = Regex::new(&a[i], o.flags)?;
    let text = chars(&a[i + 1]);
    let spec = chars(&a[i + 2]);
    let empty_pat = a[i].is_empty();
    let mut offset = parse_index(&o.start, text.len())?.clamp(0, text.len() as i64) as usize;
    let mut out: String = text[..offset].iter().collect();
    let mut count = 0usize;
    while offset <= text.len() {
        if empty_pat && offset >= text.len() && count > 0 {
            break;
        }
        let Some(caps) = find(&re, &text, offset)? else {
            break;
        };
        let Some((s, e)) = caps[0] else { break };
        count += 1;
        out.extend(&text[offset..s]);
        // substitution
        let mut k = 0;
        while k < spec.len() {
            let c = spec[k];
            if c == '&' {
                out.extend(&text[s..e]);
                k += 1;
            } else if c == '\\' && k + 1 < spec.len() {
                let d = spec[k + 1];
                if let Some(n) = d.to_digit(10) {
                    if let Some(Some((gs, ge))) = caps.get(n as usize) {
                        out.extend(&text[*gs..*ge]);
                    }
                    k += 2;
                } else if d == '&' || d == '\\' {
                    out.push(d);
                    k += 2;
                } else {
                    out.push('\\');
                    k += 1;
                }
            } else {
                out.push(c);
                k += 1;
            }
        }
        check_size(out.len())?;
        offset = e;
        if s == e {
            if offset < text.len() {
                out.push(text[offset]);
            }
            offset += 1;
        }
        if !o.all {
            break;
        }
    }
    if offset < text.len() {
        out.extend(&text[offset..]);
    }
    if let Some(v) = a.get(i + 3) {
        it.set_var2(v, out)?;
        return Ok(count.to_string());
    }
    Ok(out)
}

fn cmd_array(it: &mut Interp, a: &[String]) -> TclResult {
    const SUBS: &[&str] = &[
        "anymore",
        "donesearch",
        "exists",
        "get",
        "names",
        "nextelement",
        "set",
        "size",
        "startsearch",
        "statistics",
        "unset",
    ];
    if a.len() < 3 {
        return Err(wrong_args("array subcommand ?arg ...?"));
    }
    let sub = get_index(&a[1], SUBS, "subcommand")?;
    let name = &a[2];
    let args = &a[3..];
    let w = |u: &str| wrong_args(&format!("array {sub} arrayName{u}"));
    let var = it.array_var(name, sub == "set").ok().flatten();
    let is_array = var
        .as_ref()
        .is_some_and(|v| matches!(v.borrow().val, VarVal::Array(_)));
    match sub {
        "exists" => {
            if !args.is_empty() {
                return Err(w(""));
            }
            Ok(if is_array { "1" } else { "0" }.into())
        }
        "size" => {
            if !args.is_empty() {
                return Err(w(""));
            }
            Ok(match &var {
                Some(v) => match &v.borrow().val {
                    VarVal::Array(m) => m.len().to_string(),
                    _ => "0".into(),
                },
                None => "0".into(),
            })
        }
        "names" | "get" => {
            if args.len() > 2 || (sub == "get" && args.len() > 1) {
                return Err(w(if sub == "names" {
                    " ?mode? ?pattern?"
                } else {
                    " ?pattern?"
                }));
            }
            let (mode, pat) = match args {
                [m, p] => (
                    get_index(m, &["-exact", "-glob", "-regexp"], "option")?,
                    Some(p.clone()),
                ),
                [p] => ("-glob", Some(p.clone())),
                _ => ("-glob", None),
            };
            let re = if mode == "-regexp" {
                match &pat {
                    Some(p) => Some(Regex::new(p, Flags::default())?),
                    None => None,
                }
            } else {
                None
            };
            let pairs: Vec<(String, String)> = match &var {
                Some(v) => match &v.borrow().val {
                    VarVal::Array(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                    _ => vec![],
                },
                None => vec![],
            };
            let mut out: Vec<String> = Vec::new();
            for (k, v) in pairs {
                let ok = match (&pat, mode) {
                    (None, _) => true,
                    (Some(p), "-exact") => *p == k,
                    (Some(p), "-glob") => crate::glob::glob_match(p, &k, false),
                    _ => match &re {
                        Some(r) => r.is_match(&k)?,
                        None => true,
                    },
                };
                if ok {
                    out.push(k);
                    if sub == "get" {
                        out.push(v);
                    }
                }
            }
            Ok(format_list(&out))
        }
        "set" => {
            if args.len() != 1 {
                return Err(w(" list"));
            }
            let l = parse_list(&args[0])?;
            if l.len() % 2 != 0 {
                return Err(TclError::msg("list must have an even number of elements"));
            }
            match &var {
                Some(v) => {
                    let mut b = v.borrow_mut();
                    match &b.val {
                        VarVal::Undef => b.val = VarVal::Array(Default::default()),
                        VarVal::Scalar(_) | VarVal::Array(_) => {}
                    }
                }
                None => {
                    return Err(TclError::msg(format!(
                        "can't set \"{name}\": variable isn't array"
                    )));
                }
            }
            for p in l.chunks(2) {
                it.set_var2(&format!("{name}({})", p[0]), p[1].clone())?;
            }
            Ok(String::new())
        }
        "unset" => {
            if args.len() > 1 {
                return Err(w(" ?pattern?"));
            }
            match args.first() {
                None => {
                    if is_array {
                        it.unset_var2(name, false)?;
                    }
                }
                Some(p) => {
                    let keys: Vec<String> = match &var {
                        Some(v) => match &v.borrow().val {
                            VarVal::Array(m) => m
                                .keys()
                                .filter(|k| crate::glob::glob_match(p, k, false))
                                .cloned()
                                .collect(),
                            _ => vec![],
                        },
                        None => vec![],
                    };
                    for k in keys {
                        it.unset_var2(&format!("{name}({k})"), false)?;
                    }
                }
            }
            Ok(String::new())
        }
        "statistics" => Ok(String::from("no statistics")),
        "startsearch" => {
            if !is_array {
                return Err(TclError::msg(format!("\"{name}\" isn't an array")));
            }
            Ok(format!("s-1-{name}"))
        }
        _ => Err(TclError::msg(format!("array {sub} is not supported"))),
    }
}

#[cfg(test)]
mod tests {
    use super::concat;
    #[test]
    fn concat_trims() {
        assert_eq!(concat(&[" a ".into(), "".into(), "b c ".into()]), "a b c");
    }
}
