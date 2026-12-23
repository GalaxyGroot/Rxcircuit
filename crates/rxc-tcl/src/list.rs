// SPDX-License-Identifier: MIT
//! Tcl lists: parsing (TclFindElement) and formatting (TclScanElement/TclConvertElement).

use crate::parse::backslash;
use crate::TclError;

fn is_list_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Split a string into list elements with Tcl's rules.
pub fn parse_list(s: &str) -> Result<Vec<String>, TclError> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let n = b.len();
    loop {
        while i < n && is_list_space(b[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        match b[i] {
            b'{' => {
                let start = i + 1;
                let mut depth = 1;
                let mut j = start;
                while j < n {
                    match b[j] {
                        b'\\' => {
                            j += 1;
                        }
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                if j >= n {
                    return Err(TclError::with_code(
                        "unmatched open brace in list",
                        "TCL VALUE LIST BRACE",
                    ));
                }
                out.push(String::from_utf8_lossy(&b[start..j]).into_owned());
                j += 1;
                if j < n && !is_list_space(b[j]) {
                    let extra = next_char(s, j);
                    return Err(TclError::with_code(
                        format!("list element in braces followed by \"{extra}\" instead of space"),
                        "TCL VALUE LIST JUNK",
                    ));
                }
                i = j;
            }
            b'"' => {
                let mut buf: Vec<u8> = Vec::new();
                let mut j = i + 1;
                let mut closed = false;
                while j < n {
                    match b[j] {
                        b'\\' => {
                            let (txt, nj) = backslash(b, j);
                            buf.extend_from_slice(txt.as_bytes());
                            j = nj;
                            continue;
                        }
                        b'"' => {
                            closed = true;
                            break;
                        }
                        c => buf.push(c),
                    }
                    j += 1;
                }
                if !closed {
                    return Err(TclError::with_code(
                        "unmatched open quote in list",
                        "TCL VALUE LIST QUOTE",
                    ));
                }
                out.push(String::from_utf8_lossy(&buf).into_owned());
                j += 1;
                if j < n && !is_list_space(b[j]) {
                    let extra = next_char(s, j);
                    return Err(TclError::with_code(
                        format!("list element in quotes followed by \"{extra}\" instead of space"),
                        "TCL VALUE LIST JUNK",
                    ));
                }
                i = j;
            }
            _ => {
                let mut buf: Vec<u8> = Vec::new();
                let mut j = i;
                while j < n && !is_list_space(b[j]) {
                    if b[j] == b'\\' {
                        let (txt, nj) = backslash(b, j);
                        buf.extend_from_slice(txt.as_bytes());
                        j = nj;
                    } else {
                        buf.push(b[j]);
                        j += 1;
                    }
                }
                out.push(String::from_utf8_lossy(&buf).into_owned());
                i = j;
            }
        }
    }
    Ok(out)
}

fn next_char(s: &str, j: usize) -> String {
    // the junk text Tcl reports: the rest of the element up to the next space
    let rest = s.get(j..).unwrap_or("");
    let end = rest
        .char_indices()
        .find(|(_, c)| c.is_whitespace())
        .map(|(k, _)| k)
        .unwrap_or(rest.len());
    rest.get(..end).unwrap_or("").chars().take(20).collect()
}

#[derive(PartialEq, Clone, Copy)]
enum Conv {
    None,
    Brace,
    Escape,
    Mask,
}

fn scan_element(s: &str, quote_hash: bool) -> Conv {
    let b = s.as_bytes();
    if b.is_empty() {
        return Conv::Brace;
    }
    let mut forbid_none = false;
    let mut require_escape = false;
    let mut prefer_escape = false;
    let mut prefer_brace = false;
    let mut brace_count: i64 = 0;
    if b[0] == b'{' || b[0] == b'"' {
        forbid_none = true;
        prefer_brace = true;
    }
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'{' => {
                brace_count += 1;
            }
            b'}' => {
                brace_count -= 1;
                if brace_count < 0 {
                    require_escape = true;
                }
            }
            b']' | b'"' => {
                forbid_none = true;
                prefer_escape = true;
            }
            b'[' | b'$' | b';' | b' ' | 0x0c | b'\n' | b'\r' | b'\t' | 0x0b => {
                forbid_none = true;
                prefer_brace = true;
            }
            b'\\' => {
                if i + 1 >= b.len() {
                    require_escape = true;
                } else if b[i + 1] == b'\n' {
                    require_escape = true;
                    i += 1;
                } else {
                    if matches!(b[i + 1], b'{' | b'}' | b'\\') {
                        i += 1;
                    }
                    forbid_none = true;
                    prefer_brace = true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if brace_count != 0 {
        require_escape = true;
    }
    if require_escape {
        return Conv::Escape;
    }
    if prefer_escape && !prefer_brace {
        return Conv::Mask;
    }
    if forbid_none || (quote_hash && b[0] == b'#') {
        return Conv::Brace;
    }
    Conv::None
}

fn convert_element(s: &str, conv: Conv, quote_hash: bool, out: &mut String) {
    match conv {
        Conv::None => out.push_str(s),
        Conv::Brace => {
            out.push('{');
            out.push_str(s);
            out.push('}');
        }
        Conv::Escape | Conv::Mask => {
            let mut chars = s.chars().peekable();
            if quote_hash && s.starts_with('#') {
                out.push_str("\\#");
                chars.next();
            } else if conv == Conv::Mask && s.starts_with('{') {
                out.push_str("\\{");
                chars.next();
            }
            for c in chars {
                match c {
                    ']' | '[' | '$' | ';' | ' ' | '\\' | '"' => {
                        out.push('\\');
                        out.push(c);
                    }
                    '{' | '}' => {
                        if conv == Conv::Escape {
                            out.push('\\');
                        }
                        out.push(c);
                    }
                    '\u{c}' => out.push_str("\\f"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{b}' => out.push_str("\\v"),
                    _ => out.push(c),
                }
            }
        }
    }
}

/// Quote one element as it would appear in a list (first position).
pub fn quote_element(s: &str) -> String {
    let mut out = String::new();
    convert_element(s, scan_element(s, true), true, &mut out);
    out
}

/// Format elements as a Tcl list string, byte-identical to Tcl 8.6.
pub fn format_list<S: AsRef<str>>(items: &[S]) -> String {
    let mut out = String::new();
    for (k, it) in items.iter().enumerate() {
        if k > 0 {
            out.push(' ');
        }
        let s = it.as_ref();
        let qh = k == 0;
        convert_element(s, scan_element(s, qh), qh, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_matches_tcl() {
        let items = [
            "", "a{", "a b", "a\"b", "a]", "{a", "a\\", "a\\b", "{a b}", "#a", "a#", "x{", "{a]}",
            "a\nb", "\\\n", "a$b", "a}", "}a", "{", "\"", "\"a b",
        ];
        assert_eq!(
            format_list(&items),
            "{} a\\{ {a b} a\\\"b a\\] \\{a a\\\\ {a\\b} {{a b}} #a a# x\\{ {{a]}} {a\nb} \\\\\\n {a$b} a\\} \\}a \\{ {\"} {\"a b}"
        );
        assert_eq!(format_list(&["#a", "#b"]), "{#a} #b");
    }

    #[test]
    fn parse_basic() {
        assert_eq!(
            parse_list(" a {b c} \"d e\" f\\ g ").ok(),
            Some(vec![
                "a".to_string(),
                "b c".into(),
                "d e".into(),
                "f g".into()
            ])
        );
        assert!(parse_list("{a").is_err());
        assert!(parse_list("{a}b").is_err());
    }
}
