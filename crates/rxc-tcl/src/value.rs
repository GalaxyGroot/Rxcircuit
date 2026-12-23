// SPDX-License-Identifier: MIT
//! Numbers, booleans and indices as Tcl reads and prints them.

use crate::TclError;

/// A numeric value inside `expr`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Num {
    Int(i64),
    Dbl(f64),
}

impl Num {
    pub fn to_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Dbl(d) => d,
        }
    }
    pub fn to_tcl(self) -> String {
        match self {
            Num::Int(i) => i.to_string(),
            Num::Dbl(d) => fmt_double(d),
        }
    }
}

pub fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')
}

fn trim_tcl(s: &str) -> &str {
    s.trim_matches(is_space)
}

/// Parse an integer with Tcl syntax: optional sign, `0x` `0o` `0b` `0d` prefixes,
/// legacy octal with a leading zero, surrounding white space.
pub fn parse_int(s: &str) -> Option<i64> {
    let t = trim_tcl(s);
    let (neg, body) = if let Some(r) = t.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = t.strip_prefix('+') {
        (false, r)
    } else {
        (false, t)
    };
    if body.is_empty() {
        return None;
    }
    let (radix, digits) = if let Some(r) = body.strip_prefix("0x").or(body.strip_prefix("0X")) {
        (16, r)
    } else if let Some(r) = body.strip_prefix("0o").or(body.strip_prefix("0O")) {
        (8, r)
    } else if let Some(r) = body.strip_prefix("0b").or(body.strip_prefix("0B")) {
        (2, r)
    } else if let Some(r) = body.strip_prefix("0d").or(body.strip_prefix("0D")) {
        (10, r)
    } else if body.len() > 1 && body.starts_with('0') {
        (8, &body[1..])
    } else {
        (10, body)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let mag = u64::from_str_radix(digits, radix).ok()?;
    if neg {
        if mag <= (i64::MAX as u64) + 1 {
            Some((mag as i64).wrapping_neg())
        } else {
            None
        }
    } else if radix != 10 {
        // hex/octal/binary literals up to 64 bits wrap like C (0xffffffffffffffff == -1)
        Some(mag as i64)
    } else if mag <= i64::MAX as u64 {
        Some(mag as i64)
    } else {
        None
    }
}

/// True when `s` looks like a legacy octal number with invalid digits ("08", "-09").
pub fn bad_octal(s: &str) -> bool {
    let t = trim_tcl(s);
    let b = t.trim_start_matches(['-', '+']);
    b.len() > 1
        && b.starts_with('0')
        && b.chars().all(|c| c.is_ascii_digit())
        && b.contains(['8', '9'])
}

/// Parse a double with Tcl syntax (also accepts integers, Inf, NaN).
pub fn parse_double(s: &str) -> Option<f64> {
    if let Some(i) = parse_int(s) {
        return Some(i as f64);
    }
    let t = trim_tcl(s);
    if t.is_empty() {
        return None;
    }
    let b = t.trim_start_matches(['-', '+']);
    // reject forms Rust accepts but Tcl does not
    if b.contains('_') || b.starts_with("0x") || b.starts_with("0X") {
        return None;
    }
    let lower = b.to_ascii_lowercase();
    if lower == "inf" || lower == "infinity" || lower == "nan" {
        let v: f64 = if lower == "nan" {
            f64::NAN
        } else {
            f64::INFINITY
        };
        return Some(if t.starts_with('-') { -v } else { v });
    }
    if !b
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    if bad_octal(t) {
        return None;
    }
    t.parse::<f64>().ok()
}

/// Parse an int or a double.
pub fn parse_num(s: &str) -> Option<Num> {
    if let Some(i) = parse_int(s) {
        return Some(Num::Int(i));
    }
    parse_double(s).map(Num::Dbl)
}

/// Format a double the way Tcl 8.6 does (shortest round-trip digits).
pub fn fmt_double(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Inf".into() } else { "-Inf".into() };
    }
    let e = format!("{f:e}");
    let (mant, exp) = match e.split_once('e') {
        Some(p) => p,
        None => return e,
    };
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if !(-4..=16).contains(&exp) {
        let mut it = digits.chars();
        if let Some(c) = it.next() {
            out.push(c);
        }
        let rest: String = it.collect();
        if !rest.is_empty() {
            out.push('.');
            out.push_str(&rest);
        }
        out.push_str(&format!("e{exp:+}"));
        return out;
    }
    if exp >= 0 {
        let ip = (exp + 1) as usize;
        if digits.len() <= ip {
            out.push_str(&digits);
            for _ in digits.len()..ip {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..ip]);
            out.push('.');
            out.push_str(&digits[ip..]);
        }
    } else {
        out.push_str("0.");
        for _ in 0..(-exp - 1) {
            out.push('0');
        }
        out.push_str(&digits);
    }
    out
}

/// Tcl_GetBoolean.
pub fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim_matches(is_space);
    if let Some(n) = parse_num(t) {
        return match n {
            Num::Int(i) => Some(i != 0),
            Num::Dbl(d) => {
                if d.is_nan() {
                    None
                } else {
                    Some(d != 0.0)
                }
            }
        };
    }
    let l = t.to_ascii_lowercase();
    if l.is_empty() {
        return None;
    }
    let pre = |w: &str, min: usize| l.len() >= min && w.starts_with(l.as_str());
    if pre("true", 1) || pre("yes", 1) || pre("on", 2) {
        Some(true)
    } else if pre("false", 1) || pre("no", 1) || pre("off", 2) {
        Some(false)
    } else {
        None
    }
}

pub fn get_int(s: &str) -> Result<i64, TclError> {
    match parse_int(s) {
        Some(i) => Ok(i),
        None => {
            if bad_octal(s) {
                Err(TclError::with_code(
                    format!("expected integer but got \"{s}\" (looks like invalid octal number)"),
                    "TCL VALUE NUMBER",
                ))
            } else {
                Err(TclError::with_code(
                    format!("expected integer but got \"{s}\""),
                    "TCL VALUE NUMBER",
                ))
            }
        }
    }
}

pub fn get_double(s: &str) -> Result<f64, TclError> {
    parse_double(s).ok_or_else(|| {
        TclError::with_code(
            format!("expected floating-point number but got \"{s}\""),
            "TCL VALUE NUMBER",
        )
    })
}

pub fn get_bool(s: &str) -> Result<bool, TclError> {
    parse_bool(s).ok_or_else(|| {
        TclError::with_code(
            format!("expected boolean value but got \"{s}\""),
            "TCL VALUE NUMBER",
        )
    })
}

/// Parse a Tcl index (`5`, `end`, `end-2`, `3+1`, `end+1`) against a length.
/// Returns a possibly out-of-range signed position.
pub fn parse_index(s: &str, len: usize) -> Result<i64, TclError> {
    let err = || {
        TclError::with_code(
            format!("bad index \"{s}\": must be integer?[+-]integer? or end?[+-]integer?"),
            "TCL VALUE INDEX",
        )
    };
    let t = s.trim_matches(is_space);
    let len = len as i64;
    let (base, rest) = if let Some(r) = t.strip_prefix("end") {
        (len - 1, r)
    } else {
        // integer, possibly followed by +n / -n
        let bytes = t.as_bytes();
        let mut i = 0;
        if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
            i += 1;
        }
        while i < bytes.len() && (bytes[i] as char).is_ascii_alphanumeric() {
            i += 1;
        }
        let first = t.get(..i).ok_or_else(err)?;
        let v = parse_int(first).ok_or_else(err)?;
        (v, t.get(i..).unwrap_or(""))
    };
    if rest.is_empty() {
        return Ok(base);
    }
    let (sign, num) = if let Some(r) = rest.strip_prefix('+') {
        (1i64, r)
    } else if let Some(r) = rest.strip_prefix('-') {
        (-1i64, r)
    } else {
        return Err(err());
    };
    if num.starts_with(['+', '-']) || num.is_empty() {
        return Err(err());
    }
    let n = parse_int(num).ok_or_else(err)?;
    Ok(base.wrapping_add(sign.wrapping_mul(n)))
}

/// Checks a string against the size limit.
pub fn check_size(n: usize) -> Result<(), TclError> {
    if n > crate::MAX_STRING {
        Err(TclError::with_code(
            "string size limit exceeded",
            "TCL MEMORY",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn doubles() {
        assert_eq!(fmt_double(1e-5), "1e-5");
        assert_eq!(fmt_double(1e20), "1e+20");
        assert_eq!(fmt_double(1e16), "10000000000000000.0");
        assert_eq!(fmt_double(1e17), "1e+17");
        assert_eq!(fmt_double(1.0 / 3.0), "0.3333333333333333");
        assert_eq!(fmt_double(100.0), "100.0");
        assert_eq!(fmt_double(-0.0), "-0.0");
        assert_eq!(fmt_double(0.0001), "0.0001");
        assert_eq!(fmt_double(1.5e300), "1.5e+300");
        assert_eq!(fmt_double(123456789012345678.0), "1.2345678901234568e+17");
    }
    #[test]
    fn ints() {
        assert_eq!(parse_int(" 0x10 "), Some(16));
        assert_eq!(parse_int("010"), Some(8));
        assert_eq!(parse_int("08"), None);
        assert_eq!(parse_int("-5"), Some(-5));
        assert_eq!(parse_int("abc"), None);
        assert_eq!(parse_index("end-1", 5).ok(), Some(3));
        assert_eq!(parse_index("2+1", 5).ok(), Some(3));
    }
}
