// SPDX-License-Identifier: MIT
//! `format` and `scan`.

use crate::value::{check_size, get_double, get_int, is_space, parse_int};
use crate::{TclError, TclResult};

fn spec_err(m: &str) -> TclError {
    TclError::with_code(m, "TCL FORMAT")
}

/// C-style `%e` with a two-digit (minimum) signed exponent.
pub fn fmt_e(x: f64, prec: usize, upper: bool) -> String {
    if !x.is_finite() {
        return fmt_nonfinite(x, upper);
    }
    let s = format!("{x:.prec$e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let ev: i32 = e.parse().unwrap_or(0);
    let sign = if ev < 0 { '-' } else { '+' };
    let a = ev.unsigned_abs();
    let r = if a < 10 {
        format!("{m}e{sign}0{a}")
    } else {
        format!("{m}e{sign}{a}")
    };
    if upper {
        r.to_uppercase()
    } else {
        r
    }
}

fn fmt_nonfinite(x: f64, upper: bool) -> String {
    let s = if x.is_nan() {
        "nan"
    } else if x > 0.0 {
        "inf"
    } else {
        "-inf"
    };
    if upper {
        s.to_uppercase()
    } else {
        s.to_string()
    }
}

/// C-style `%g`.
pub fn fmt_g(x: f64, prec: Option<usize>, alt: bool, upper: bool) -> String {
    if !x.is_finite() {
        return fmt_nonfinite(x, upper);
    }
    let p = match prec {
        None => 6,
        Some(0) => 1,
        Some(p) => p,
    };
    let e = fmt_e(x, p - 1, false);
    let exp: i64 = e
        .split_once('e')
        .and_then(|(_, x)| x.parse().ok())
        .unwrap_or(0);
    let mut s = if exp < -4 || exp >= p as i64 {
        e
    } else {
        let fp = (p as i64 - 1 - exp).max(0) as usize;
        format!("{x:.fp$}")
    };
    if !alt {
        // strip trailing zeros of the fraction
        let (mant, exps) = match s.find('e') {
            Some(i) => (s[..i].to_string(), s[i..].to_string()),
            None => (s.clone(), String::new()),
        };
        let mant = if mant.contains('.') {
            mant.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            mant
        };
        s = mant + &exps;
    } else if !s.contains('.') {
        match s.find('e') {
            Some(i) => s.insert(i, '.'),
            None => s.push('.'),
        }
    }
    if upper {
        s.to_uppercase()
    } else {
        s
    }
}

struct Spec {
    minus: bool,
    plus: bool,
    space: bool,
    zero: bool,
    hash: bool,
    width: usize,
    prec: Option<usize>,
}

fn pad(body: String, sign: &str, prefix: &str, sp: &Spec, numeric: bool) -> String {
    let len = sign.chars().count() + prefix.chars().count() + body.chars().count();
    if len >= sp.width {
        return format!("{sign}{prefix}{body}");
    }
    let fill = sp.width - len;
    if sp.minus {
        format!("{sign}{prefix}{body}{}", " ".repeat(fill))
    } else if sp.zero && numeric {
        format!("{sign}{prefix}{}{body}", "0".repeat(fill))
    } else {
        format!("{}{sign}{prefix}{body}", " ".repeat(fill))
    }
}

/// Tcl `format`.
pub fn format(fmt: &str, args: &[String]) -> TclResult {
    let f: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut argi = 0usize;
    let mut positional: Option<bool> = None;
    while i < f.len() {
        let c = f[i];
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if f.get(i) == Some(&'%') {
            out.push('%');
            i += 1;
            continue;
        }
        // XPG3 position
        let save = i;
        let mut n = 0usize;
        while f.get(i).is_some_and(|c| c.is_ascii_digit()) {
            n = n
                .saturating_mul(10)
                .saturating_add(f[i].to_digit(10).unwrap_or(0) as usize);
            i += 1;
        }
        let mut pos_arg: Option<usize> = None;
        if i > save && f.get(i) == Some(&'$') {
            i += 1;
            if positional == Some(false) {
                return Err(spec_err(
                    "cannot mix \"%\" and \"%n$\" conversion specifiers",
                ));
            }
            positional = Some(true);
            if n == 0 || n > args.len() {
                return Err(spec_err("\"%n$\" argument index out of range"));
            }
            pos_arg = Some(n - 1);
        } else {
            i = save;
            if positional == Some(true) {
                return Err(spec_err(
                    "cannot mix \"%\" and \"%n$\" conversion specifiers",
                ));
            }
            positional = Some(false);
        }
        let mut sp = Spec {
            minus: false,
            plus: false,
            space: false,
            zero: false,
            hash: false,
            width: 0,
            prec: None,
        };
        while let Some(&c) = f.get(i) {
            match c {
                '-' => sp.minus = true,
                '+' => sp.plus = true,
                ' ' => sp.space = true,
                '0' => sp.zero = true,
                '#' => sp.hash = true,
                _ => break,
            }
            i += 1;
        }
        let mut next_arg = |argi: &mut usize| -> Result<String, TclError> {
            if let Some(p) = pos_arg.take() {
                return args
                    .get(p)
                    .cloned()
                    .ok_or_else(|| spec_err("\"%n$\" argument index out of range"));
            }
            let a = args
                .get(*argi)
                .cloned()
                .ok_or_else(|| spec_err("not enough arguments for all format specifiers"))?;
            *argi += 1;
            Ok(a)
        };
        if f.get(i) == Some(&'*') {
            i += 1;
            let w = get_int(&next_arg(&mut argi)?)?;
            if w < 0 {
                sp.minus = true;
            }
            sp.width = w.unsigned_abs() as usize;
        } else {
            while f.get(i).is_some_and(|c| c.is_ascii_digit()) {
                sp.width = sp
                    .width
                    .saturating_mul(10)
                    .saturating_add(f[i].to_digit(10).unwrap_or(0) as usize);
                i += 1;
            }
        }
        if f.get(i) == Some(&'.') {
            i += 1;
            if f.get(i) == Some(&'*') {
                i += 1;
                let p = get_int(&next_arg(&mut argi)?)?;
                sp.prec = Some(p.max(0) as usize);
            } else {
                let mut p = 0usize;
                while f.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    p = p
                        .saturating_mul(10)
                        .saturating_add(f[i].to_digit(10).unwrap_or(0) as usize);
                    i += 1;
                }
                sp.prec = Some(p);
            }
        }
        check_size(sp.width)?;
        check_size(sp.prec.unwrap_or(0))?;
        let mut short = false;
        loop {
            match f.get(i) {
                Some('h') => {
                    short = true;
                    i += 1;
                }
                Some('l') | Some('L') | Some('j') | Some('z') | Some('t') | Some('q')
                    if f.get(i) != Some(&'q') =>
                {
                    i += 1;
                }
                _ => break,
            }
        }
        let Some(&conv) = f.get(i) else {
            return Err(spec_err("format string ended in middle of field specifier"));
        };
        i += 1;
        match conv {
            's' => {
                let a = next_arg(&mut argi)?;
                let body: String = match sp.prec {
                    Some(p) => a.chars().take(p).collect(),
                    None => a,
                };
                out.push_str(&pad(body, "", "", &sp, false));
            }
            'c' => {
                let v = get_int(&next_arg(&mut argi)?)?;
                let ch = char::from_u32(v as u32).unwrap_or('\u{fffd}');
                out.push_str(&pad(ch.to_string(), "", "", &sp, false));
            }
            'd' | 'i' => {
                let mut v = get_int(&next_arg(&mut argi)?)?;
                if short {
                    v = i64::from(v as i16);
                }
                let mut digits = v.unsigned_abs().to_string();
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                    if p == 0 && v == 0 {
                        digits.clear();
                    }
                }
                let sign = if v < 0 {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                let numeric = sp.prec.is_none();
                out.push_str(&pad(digits, sign, "", &sp, numeric));
            }
            'u' | 'x' | 'X' | 'o' | 'b' => {
                let v = get_int(&next_arg(&mut argi)?)?;
                let u: u64 = if short { u64::from(v as u16) } else { v as u64 };
                let mut digits = match conv {
                    'u' => u.to_string(),
                    'x' => format!("{u:x}"),
                    'X' => format!("{u:X}"),
                    'o' => format!("{u:o}"),
                    _ => format!("{u:b}"),
                };
                if let Some(p) = sp.prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let prefix = if sp.hash {
                    match conv {
                        'x' => "0x",
                        'X' => "0X",
                        'b' => "0b",
                        'o' if !digits.starts_with('0') => "0",
                        _ => "",
                    }
                } else {
                    ""
                };
                out.push_str(&pad(digits, "", prefix, &sp, sp.prec.is_none()));
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => {
                let x = get_double(&next_arg(&mut argi)?)?;
                let body = match conv {
                    'f' | 'F' => {
                        if x.is_finite() {
                            let p = sp.prec.unwrap_or(6);
                            let mut s = format!("{:.p$}", x.abs());
                            if sp.hash && p == 0 {
                                s.push('.');
                            }
                            s
                        } else {
                            fmt_nonfinite(x.abs(), conv == 'F')
                        }
                    }
                    'e' | 'E' => {
                        let mut s = fmt_e(x.abs(), sp.prec.unwrap_or(6), conv == 'E');
                        if sp.hash && sp.prec == Some(0) {
                            if let Some(k) = s.find(['e', 'E']) {
                                s.insert(k, '.');
                            }
                        }
                        s
                    }
                    _ => fmt_g(x.abs(), sp.prec, sp.hash, conv == 'G'),
                };
                let neg = x.is_sign_negative() && !(x.is_nan());
                let sign = if neg {
                    "-"
                } else if sp.plus {
                    "+"
                } else if sp.space {
                    " "
                } else {
                    ""
                };
                out.push_str(&pad(body, sign, "", &sp, x.is_finite()));
            }
            other => {
                return Err(spec_err(&format!("bad field specifier \"{other}\"")));
            }
        }
        check_size(out.len())?;
    }
    Ok(out)
}

/// Tcl `scan`: returns the converted values (None where a conversion did not happen)
/// and whether input ran out before the first conversion.
pub fn scan(input: &str, fmt: &str) -> Result<(Vec<Option<String>>, bool), TclError> {
    let s: Vec<char> = input.chars().collect();
    let f: Vec<char> = fmt.chars().collect();
    // first pass: count conversions & positions
    let mut results: Vec<Option<String>> = Vec::new();
    let mut slots: Vec<usize> = Vec::new(); // index into results per conversion order
    let mut si = 0usize;
    let mut fi = 0usize;
    let mut nextpos = 0usize;
    let mut any_conv = false;
    let mut eof_early = false;
    let mut failed = false;
    // count total conversions so we can size the result
    let total = count_conversions(&f)?;
    results.resize(total, None);
    let mut seq = 0usize;
    while fi < f.len() {
        let c = f[fi];
        if is_space(c) {
            while fi < f.len() && is_space(f[fi]) {
                fi += 1;
            }
            while si < s.len() && is_space(s[si]) {
                si += 1;
            }
            continue;
        }
        if c != '%' {
            if failed {
                fi += 1;
                continue;
            }
            if si >= s.len() {
                if !any_conv {
                    eof_early = true;
                }
                failed = true;
            } else if s[si] != c {
                failed = true;
            } else {
                si += 1;
            }
            fi += 1;
            continue;
        }
        fi += 1;
        if f.get(fi) == Some(&'%') {
            fi += 1;
            if !failed {
                while si < s.len() && is_space(s[si]) {
                    si += 1;
                }
                if s.get(si) == Some(&'%') {
                    si += 1;
                } else {
                    failed = true;
                }
            }
            continue;
        }
        let mut suppress = false;
        if f.get(fi) == Some(&'*') {
            suppress = true;
            fi += 1;
        }
        // width or XPG3 position
        let st = fi;
        let mut num = 0usize;
        while f.get(fi).is_some_and(|c| c.is_ascii_digit()) {
            num = num.saturating_mul(10) + f[fi].to_digit(10).unwrap_or(0) as usize;
            fi += 1;
        }
        let mut target: Option<usize> = None;
        let mut width = 0usize;
        if fi > st && f.get(fi) == Some(&'$') {
            fi += 1;
            target = Some(num.saturating_sub(1));
            while f.get(fi).is_some_and(|c| c.is_ascii_digit()) {
                width = width.saturating_mul(10) + f[fi].to_digit(10).unwrap_or(0) as usize;
                fi += 1;
            }
        } else {
            width = num;
        }
        while matches!(
            f.get(fi),
            Some('l') | Some('L') | Some('h') | Some('z') | Some('j') | Some('t')
        ) {
            fi += 1;
        }
        let Some(&conv) = f.get(fi) else {
            return Err(TclError::msg("unmatched [ in format string"));
        };
        fi += 1;
        if conv == 'c' && width != 0 {
            return Err(TclError::msg(
                "field width may not be specified in %c conversion",
            ));
        }
        let mut set: Option<(Vec<char>, bool)> = None;
        if conv == '[' {
            let mut neg = false;
            if f.get(fi) == Some(&'^') {
                neg = true;
                fi += 1;
            }
            let mut chars = Vec::new();
            if f.get(fi) == Some(&']') {
                chars.push(']');
                fi += 1;
            }
            while fi < f.len() && f[fi] != ']' {
                if f.get(fi + 1) == Some(&'-') && f.get(fi + 2).is_some_and(|&c| c != ']') {
                    let (a, b) = (f[fi], f[fi + 2]);
                    let (a, b) = if a <= b { (a, b) } else { (b, a) };
                    let mut x = a;
                    while x <= b {
                        chars.push(x);
                        x = match char::from_u32(x as u32 + 1) {
                            Some(n) => n,
                            None => break,
                        };
                        if chars.len() > 70_000 {
                            break;
                        }
                    }
                    fi += 3;
                } else {
                    chars.push(f[fi]);
                    fi += 1;
                }
            }
            if fi >= f.len() {
                return Err(TclError::msg("unmatched [ in format string"));
            }
            fi += 1;
            set = Some((chars, neg));
        }
        let slot = if suppress {
            None
        } else {
            let t = target.unwrap_or_else(|| {
                let x = nextpos;
                nextpos += 1;
                x
            });
            slots.push(t);
            Some(t)
        };
        seq += 1;
        if failed {
            continue;
        }
        if conv == 'n' {
            if let Some(t) = slot {
                if let Some(r) = results.get_mut(t) {
                    *r = Some(si.to_string());
                }
            }
            continue;
        }
        if conv != 'c' && conv != '[' {
            while si < s.len() && is_space(s[si]) {
                si += 1;
            }
        }
        if si >= s.len() {
            if !any_conv {
                eof_early = true;
            }
            failed = true;
            continue;
        }
        let maxw = if width == 0 { usize::MAX } else { width };
        let value: Option<String> = match conv {
            'c' => {
                let ch = s[si];
                si += 1;
                Some((ch as u32).to_string())
            }
            's' => {
                let st = si;
                while si < s.len() && !is_space(s[si]) && si - st < maxw {
                    si += 1;
                }
                Some(s[st..si].iter().collect())
            }
            '[' => {
                let (chars, neg) = set.unwrap_or_default();
                let st = si;
                while si < s.len() && (chars.contains(&s[si]) != neg) && si - st < maxw {
                    si += 1;
                }
                if si == st {
                    None
                } else {
                    Some(s[st..si].iter().collect())
                }
            }
            'd' | 'i' | 'u' | 'o' | 'x' | 'X' | 'b' => {
                let st = si;
                let mut k = si;
                if k < s.len() && (s[k] == '-' || s[k] == '+') && k - st < maxw {
                    k += 1;
                }
                let radix = match conv {
                    'o' => 8,
                    'x' | 'X' => 16,
                    'b' => 2,
                    _ => 10,
                };
                let mut radix = radix;
                if conv == 'i' && k < s.len() && s[k] == '0' {
                    if s.get(k + 1).is_some_and(|c| *c == 'x' || *c == 'X') {
                        radix = 16;
                        k += 2;
                    } else {
                        radix = 8;
                    }
                } else if radix == 16
                    && s.get(k) == Some(&'0')
                    && s.get(k + 1).is_some_and(|c| *c == 'x' || *c == 'X')
                {
                    k += 2;
                }
                let ds = k;
                while k < s.len() && s[k].is_digit(radix) && k - st < maxw {
                    k += 1;
                }
                if k == ds {
                    None
                } else {
                    let digits: String = s[ds..k].iter().collect();
                    let neg = s[st] == '-';
                    si = k;
                    let mag = u64::from_str_radix(&digits, radix).unwrap_or(u64::MAX);
                    let v = if neg {
                        (mag as i64).wrapping_neg()
                    } else {
                        mag as i64
                    };
                    Some(if conv == 'u' && v < 0 {
                        (v as u64).to_string()
                    } else {
                        v.to_string()
                    })
                }
            }
            'f' | 'e' | 'g' | 'E' | 'G' => {
                let st = si;
                let mut k = si;
                let lim = |k: usize| k - st < maxw;
                if k < s.len() && (s[k] == '-' || s[k] == '+') {
                    k += 1;
                }
                let mut digits = 0;
                while k < s.len() && s[k].is_ascii_digit() && lim(k) {
                    k += 1;
                    digits += 1;
                }
                if k < s.len() && s[k] == '.' && lim(k) {
                    k += 1;
                    while k < s.len() && s[k].is_ascii_digit() && lim(k) {
                        k += 1;
                        digits += 1;
                    }
                }
                if digits > 0 && k < s.len() && (s[k] == 'e' || s[k] == 'E') && lim(k) {
                    let mut k2 = k + 1;
                    if k2 < s.len() && (s[k2] == '-' || s[k2] == '+') {
                        k2 += 1;
                    }
                    if k2 < s.len() && s[k2].is_ascii_digit() {
                        k = k2;
                        while k < s.len() && s[k].is_ascii_digit() && lim(k) {
                            k += 1;
                        }
                    }
                }
                if digits == 0 {
                    None
                } else {
                    let t: String = s[st..k].iter().collect();
                    si = k;
                    t.parse::<f64>().ok().map(crate::value::fmt_double)
                }
            }
            other => {
                return Err(TclError::msg(format!(
                    "bad scan conversion character \"{other}\""
                )))
            }
        };
        match value {
            Some(v) => {
                any_conv = true;
                if let Some(t) = slot {
                    if let Some(r) = results.get_mut(t) {
                        *r = Some(v);
                    }
                }
            }
            None => failed = true,
        }
    }
    let _ = (seq, slots);
    Ok((results, eof_early && !any_conv))
}

fn count_conversions(f: &[char]) -> Result<usize, TclError> {
    let mut n = 0usize;
    let mut maxpos = 0usize;
    let mut i = 0;
    let mut has_pos = false;
    let mut has_seq = false;
    while i < f.len() {
        if f[i] != '%' {
            i += 1;
            continue;
        }
        i += 1;
        if f.get(i) == Some(&'%') {
            i += 1;
            continue;
        }
        let mut suppress = false;
        if f.get(i) == Some(&'*') {
            suppress = true;
            i += 1;
        }
        let st = i;
        let mut num = 0usize;
        while f.get(i).is_some_and(|c| c.is_ascii_digit()) {
            num = num.saturating_mul(10) + f[i].to_digit(10).unwrap_or(0) as usize;
            i += 1;
        }
        if i > st && f.get(i) == Some(&'$') {
            has_pos = true;
            i += 1;
            maxpos = maxpos.max(num);
            while f.get(i).is_some_and(|c| c.is_ascii_digit()) {
                i += 1;
            }
        } else if !suppress {
            has_seq = true;
            n += 1;
        }
        while matches!(
            f.get(i),
            Some('l') | Some('L') | Some('h') | Some('z') | Some('j') | Some('t')
        ) {
            i += 1;
        }
        if f.get(i) == Some(&'[') {
            i += 1;
            if f.get(i) == Some(&'^') {
                i += 1;
            }
            if f.get(i) == Some(&']') {
                i += 1;
            }
            while i < f.len() && f[i] != ']' {
                i += 1;
            }
        }
        i += 1;
    }
    if has_pos && has_seq {
        return Err(TclError::msg(
            "cannot mix \"%\" and \"%n$\" conversion specifiers",
        ));
    }
    if n > 100_000 || maxpos > 100_000 {
        return Err(TclError::msg("too many conversions"));
    }
    let _ = parse_int;
    Ok(n.max(maxpos))
}
