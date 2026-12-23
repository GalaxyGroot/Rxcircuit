// SPDX-License-Identifier: MIT
//! C-compatible scanning and formatting on byte strings: the `sscanf` conversions,
//! `printf` float formats and PostScript-name helpers that xcircuit's files.c uses.
//! Everything works on `&[u8]` with explicit bounds; nothing panics.
//!
//! Ported from xcircuit src/files.c (parse_ps_string, create_valid_psname,
//! find_delimiter, advancetoken, skipwhitespace, standard_delimiter_end).

/// C `isspace` in the "C" locale.
#[inline]
pub fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// C `isprint` in the "C" locale.
#[inline]
pub fn is_print(c: u8) -> bool {
    (0x20..0x7f).contains(&c)
}

/// Byte at `i`, or 0 (the C string terminator) past the end.
#[inline]
pub fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// Length up to the first NUL (C `strlen` on a buffer).
pub fn c_len(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// Index of the first non-space at or after `i` (`skipwhitespace`, which also stops at '\n').
pub fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_space(s[i]) && s[i] != b'\n' && s[i] != 0 {
        i += 1;
    }
    i
}

/// `advancetoken`: skip the current token and the whitespace after it.
pub fn advance_token(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && !is_space(s[i]) && s[i] != b'\n' && s[i] != 0 {
        i += 1;
    }
    while i < s.len() && is_space(s[i]) && s[i] != b'\n' && s[i] != 0 {
        i += 1;
    }
    i
}

/// Skip any whitespace (C `while (isspace(*p)) p++`).
pub fn skip_all_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() && is_space(s[i]) {
        i += 1;
    }
    i
}

/// `standard_delimiter_end`
pub fn delimiter_end(c: u8) -> u8 {
    match c {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    }
}

/// `find_delimiter`: index of the delimiter matching `s[start]`, honoring backslash
/// escapes. Returns the index of the terminator (or the end of the string if unmatched).
pub fn find_delimiter(s: &[u8], start: usize) -> usize {
    let source = at(s, start);
    let target = delimiter_end(source);
    let mut count = 1i32;
    let mut i = start;
    loop {
        i += 1;
        let c = at(s, i);
        if c == 0 {
            return i.min(s.len());
        }
        let prev = if i > 0 { at(s, i - 1) } else { 0 };
        if c == source && prev != b'\\' {
            count += 1;
        } else if c == target && prev != b'\\' {
            count -= 1;
        } else if c == target && prev == b'\\' && i >= 2 && at(s, i - 2) == b'\\' {
            // (bscnt % 1) == 0 is always true in the C code
            count -= 1;
        }
        if count == 0 {
            return i;
        }
    }
}

/// Result of a numeric scan: the value and the index after the number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scanned<T> {
    pub value: T,
    pub end: usize,
}

/// `strtol`-style integer scan as `sscanf("%d")` does it (base 10, wrapping like glibc
/// `strtol` saturates to long and then the conversion truncates).
pub fn scan_long(s: &[u8], i: usize) -> Option<Scanned<i64>> {
    let mut j = skip_all_ws(s, i);
    let mut neg = false;
    if at(s, j) == b'+' || at(s, j) == b'-' {
        neg = at(s, j) == b'-';
        j += 1;
    }
    let start = j;
    let mut v: i64 = 0;
    let mut overflow = false;
    while at(s, j).is_ascii_digit() {
        let d = (at(s, j) - b'0') as i64;
        match v.checked_mul(10).and_then(|x| x.checked_add(d)) {
            Some(n) => v = n,
            None => overflow = true,
        }
        j += 1;
    }
    if j == start {
        return None;
    }
    let value = if overflow {
        if neg {
            i64::MIN
        } else {
            i64::MAX
        }
    } else if neg {
        -v
    } else {
        v
    };
    Some(Scanned { value, end: j })
}

/// `sscanf("%d")`
pub fn scan_int(s: &[u8], i: usize) -> Option<Scanned<i32>> {
    scan_long(s, i).map(|r| Scanned {
        value: r.value as i32,
        end: r.end,
    })
}

/// `sscanf("%hd")`
pub fn scan_short(s: &[u8], i: usize) -> Option<Scanned<i16>> {
    scan_long(s, i).map(|r| Scanned {
        value: r.value as i16,
        end: r.end,
    })
}

/// `sscanf("%i")`: decimal, 0x hex or 0 octal.
pub fn scan_i(s: &[u8], i: usize) -> Option<Scanned<i32>> {
    let mut j = skip_all_ws(s, i);
    let mut neg = false;
    if at(s, j) == b'+' || at(s, j) == b'-' {
        neg = at(s, j) == b'-';
        j += 1;
    }
    let (base, mut k) =
        if at(s, j) == b'0' && (at(s, j + 1) | 0x20) == b'x' && at(s, j + 2).is_ascii_hexdigit() {
            (16u32, j + 2)
        } else if at(s, j) == b'0' {
            (8u32, j)
        } else {
            (10u32, j)
        };
    let start = k;
    let mut v: i64 = 0;
    while let Some(d) = (at(s, k) as char).to_digit(base) {
        v = v.saturating_mul(base as i64).saturating_add(d as i64);
        k += 1;
    }
    if k == start {
        return None;
    }
    let v = if neg { -v } else { v };
    Some(Scanned {
        value: v as i32,
        end: k,
    })
}

/// `strtod`-style scan as glibc `sscanf("%f")` does it: decimal with optional exponent,
/// plus `inf`, `infinity` and `nan` (case-insensitive). Returns a double; callers convert
/// to `f32` as the C code stores into a `float`.
pub fn scan_double(s: &[u8], i: usize) -> Option<Scanned<f64>> {
    let mut j = skip_all_ws(s, i);
    let begin = j;
    if at(s, j) == b'+' || at(s, j) == b'-' {
        j += 1;
    }
    // inf / nan
    let lower = |k: usize| at(s, k).to_ascii_lowercase();
    if lower(j) == b'i' && lower(j + 1) == b'n' && lower(j + 2) == b'f' {
        let mut e = j + 3;
        if (0..5).all(|n| lower(e + n) == b"inity"[n]) {
            e += 5;
        }
        let neg = at(s, begin) == b'-';
        return Some(Scanned {
            value: if neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            },
            end: e,
        });
    }
    if lower(j) == b'n' && lower(j + 1) == b'a' && lower(j + 2) == b'n' {
        return Some(Scanned {
            value: f64::NAN,
            end: j + 3,
        });
    }
    let mut digits = 0;
    while at(s, j).is_ascii_digit() {
        j += 1;
        digits += 1;
    }
    if at(s, j) == b'.' {
        j += 1;
        while at(s, j).is_ascii_digit() {
            j += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let mantissa_end = j;
    if (at(s, j) | 0x20) == b'e' {
        let mut k = j + 1;
        if at(s, k) == b'+' || at(s, k) == b'-' {
            k += 1;
        }
        if at(s, k).is_ascii_digit() {
            while at(s, k).is_ascii_digit() {
                k += 1;
            }
            j = k;
        }
    }
    let _ = mantissa_end;
    let text = std::str::from_utf8(s.get(begin..j)?).ok()?;
    let value: f64 = text.parse().ok()?;
    Some(Scanned { value, end: j })
}

/// `sscanf("%f")` into a C `float`.
pub fn scan_float(s: &[u8], i: usize) -> Option<Scanned<f32>> {
    scan_double(s, i).map(|r| Scanned {
        value: r.value as f32,
        end: r.end,
    })
}

/// `sscanf("%3o")`: up to three octal digits.
pub fn scan_octal3(s: &[u8], i: usize) -> (u32, usize) {
    let mut v = 0u32;
    let mut j = i;
    while j < i + 3 && (b'0'..b'8').contains(&at(s, j)) {
        v = v * 8 + (at(s, j) - b'0') as u32;
        j += 1;
    }
    (v, j)
}

/// `sscanf("%Ns")`: the next whitespace-delimited word (at most `max` bytes), or `None`.
pub fn scan_word(s: &[u8], i: usize, max: usize) -> Option<(Vec<u8>, usize)> {
    let mut j = skip_all_ws(s, i);
    let start = j;
    while j < s.len() && s[j] != 0 && !is_space(s[j]) && j - start < max {
        j += 1;
    }
    if j == start {
        None
    } else {
        Some((s[start..j].to_vec(), j))
    }
}

/// `parse_ps_string`: decode a PostScript name or string body (backslash escapes and
/// `\ooo` octal), stopping at the end, or at whitespace if `spacelegal` is false.
/// Strips one leading '@' if `strip`. `size` is the C buffer limit (result is truncated).
pub fn parse_ps_string(src: &[u8], size: usize, spacelegal: bool, strip: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    if strip && at(src, 0) == b'@' {
        i = 1;
    }
    loop {
        let c = at(src, i);
        if c == 0 || (is_space(c) && !spacelegal) {
            break;
        }
        if c == b'\\' {
            i += 1;
            let d = at(src, i);
            if (b'0'..b'8').contains(&d) {
                let (v, _) = scan_octal3(src, i);
                out.push(v as u8);
                i += 2;
            } else {
                out.push(d);
                if d == 0 {
                    break;
                }
            }
        } else {
            out.push(c);
        }
        i += 1;
        if out.len() > size {
            out.truncate(size);
            break;
        }
    }
    out
}

/// `create_valid_psname`: escape characters that are special in PostScript as `\ooo`,
/// prepending '@' when `need_prefix` (unless the name starts with "p_").
/// Returns the input unchanged if nothing needs escaping and no prefix is needed.
pub fn create_valid_psname(name: &[u8], need_prefix: bool) -> Vec<u8> {
    const ILLEGAL: &[u8] = b"/}{][)(<> %";
    let prepend = need_prefix && !name.starts_with(b"p_");
    let needs_escape = |c: u8| !is_print(c) || is_space(c) || ILLEGAL.contains(&c);
    let mut isize = name.len();
    if !(need_prefix && name.starts_with(b"p_")) {
        isize += 1;
    }
    for &c in name {
        if needs_escape(c) {
            isize += 3;
        }
    }
    if isize == name.len() {
        return name.to_vec();
    }
    let mut out = Vec::with_capacity(isize);
    if prepend {
        out.push(b'@');
    }
    for &c in name {
        if needs_escape(c) {
            // C: sprintf("\\%03o", *sptr) with a (possibly signed) char
            let v = c as i8 as i32;
            out.extend_from_slice(
                format!(
                    "\\{:03o}",
                    v as u32 & if v < 0 { 0xffff_ffff } else { 0xff }
                )
                .as_bytes(),
            );
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------- printf

/// C `printf("%.<prec>f")` of a double.
pub fn fmt_f(v: f64, prec: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() {
            "-nan".into()
        } else {
            "nan".into()
        };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    format!("{:.*}", prec, v)
}

/// C `printf("%<width>.<prec>f")`
pub fn fmt_wf(v: f64, width: usize, prec: usize) -> String {
    let s = fmt_f(v, prec);
    if s.len() < width {
        format!("{:>width$}", s, width = width)
    } else {
        s
    }
}

/// C `printf("%g")` (precision 6) of a double.
pub fn fmt_g(v: f64) -> String {
    fmt_g_prec(v, 6)
}

/// C `printf("%.<p>g")`
pub fn fmt_g_prec(v: f64, p: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() {
            "-nan".into()
        } else {
            "nan".into()
        };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }
    let p = p.max(1);
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    // Exponent after rounding to p significant digits.
    let sci = format!("{:.*e}", p - 1, v);
    let (mant, exp) = match sci.split_once('e') {
        Some((m, e)) => (m.to_string(), e.parse::<i32>().unwrap_or(0)),
        None => (sci.clone(), 0),
    };
    if exp < -4 || exp >= p as i32 {
        let m = strip_zeros(&mant);
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", m, sign, exp.abs())
    } else {
        let decimals = (p as i32 - 1 - exp).max(0) as usize;
        strip_zeros(&format!("{:.*}", decimals, v))
    }
}

fn strip_zeros(s: &str) -> String {
    if s.contains('.') {
        let t = s.trim_end_matches('0');
        t.trim_end_matches('.').to_string()
    } else {
        s.to_string()
    }
}

/// `sscanf(s, "%g", &f)` on a whole byte string: the float, if one parses.
pub fn scan_f(s: &[u8]) -> Option<f32> {
    scan_float(s, 0).map(|r| r.value)
}

/// `sscanf(s, "%i", &i)` on a whole byte string.
pub fn scan_i_str(s: &[u8]) -> Option<i32> {
    scan_i(s, 0).map(|r| r.value)
}

/// `printf("%g")`
pub fn g(v: f64) -> String {
    fmt_g(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g_format() {
        assert_eq!(fmt_g(1.0), "1");
        assert_eq!(fmt_g(0.5), "0.5");
        assert_eq!(fmt_g(100000.0), "100000");
        assert_eq!(fmt_g(1000000.0), "1e+06");
        assert_eq!(fmt_g(0.0001), "0.0001");
        assert_eq!(fmt_g(0.00001), "1e-05");
        assert_eq!(fmt_g(1.5f32 as f64), "1.5");
        assert_eq!(fmt_g(0.1f32 as f64), "0.1");
        assert_eq!(fmt_g(-2.25), "-2.25");
        assert_eq!(fmt_g(123456789.0), "1.23457e+08");
        assert_eq!(fmt_g(0.0), "0");
    }

    #[test]
    fn f_format() {
        assert_eq!(fmt_wf(1.0, 3, 3), "1.000");
        assert_eq!(fmt_wf(65280.0 / 65535.0, 4, 3), "0.996");
        assert_eq!(fmt_wf(2.6, 5, 4), "2.6000");
        assert_eq!(fmt_wf(-0.0001, 3, 3), "-0.000");
    }

    #[test]
    fn scans() {
        assert_eq!(scan_short(b"  -12 x", 0).map(|r| r.value), Some(-12));
        assert_eq!(
            scan_short(b"70000", 0).map(|r| r.value),
            Some(70000i64 as i16)
        );
        assert_eq!(scan_short(b"@v1", 0), None);
        assert_eq!(scan_float(b"1.000 ", 0).map(|r| r.value), Some(1.0));
        assert_eq!(scan_float(b"-.5e1", 0).map(|r| r.value), Some(-5.0));
        assert_eq!(scan_float(b"3.", 0).map(|r| r.value), Some(3.0));
        assert_eq!(scan_float(b"e5", 0), None);
        assert_eq!(
            scan_float(b"12e", 0).map(|r| (r.value, r.end)),
            Some((12.0, 2))
        );
        assert!(scan_float(b"inf", 0).is_some());
        assert_eq!(scan_i(b"0x1f", 0).map(|r| r.value), Some(31));
        assert_eq!(scan_i(b"017", 0).map(|r| r.value), Some(15));
    }

    #[test]
    fn ps_strings() {
        assert_eq!(parse_ps_string(b"@abc def", 99, false, true), b"abc");
        assert_eq!(parse_ps_string(b"a\\(b\\) c", 99, true, false), b"a(b) c");
        assert_eq!(parse_ps_string(b"\\101x", 99, false, false), b"Ax");
        assert_eq!(create_valid_psname(b"vdd", false), b"vdd");
        assert_eq!(create_valid_psname(b"a b", false), b"a\\040b");
        assert_eq!(create_valid_psname(b"v1", true), b"@v1");
        assert_eq!(create_valid_psname(b"p_x", true), b"p_x");
    }

    #[test]
    fn delimiters() {
        assert_eq!(find_delimiter(b"(a(b)c) d", 0), 6);
        assert_eq!(find_delimiter(b"(a\\)b)", 0), 5);
        assert_eq!(find_delimiter(b"<< /a 1 >>", 0), 9);
        assert_eq!(find_delimiter(b"(open", 0), 5);
    }
}
