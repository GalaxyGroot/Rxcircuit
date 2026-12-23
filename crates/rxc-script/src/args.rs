// SPDX-License-Identifier: MIT
//! Argument parsing shared by the `xcircuit::` commands, with the C error messages.
//!
//! Ported from xcircuit src/tclxcircuit.c (GetPositionFromList, GetXCStringFromList,
//! TclGetStringParts, TclIndexToRGB, ParseElementArguments, ParsePageArguments,
//! ParseLibArguments), src/xcircuit.c (SetHandleFromAny, UpdateStringOfHandle) and the
//! Tcl library functions they use (Tcl_WrongNumArgs, Tcl_GetIndexFromObj,
//! Tcl_GetIntFromObj, Tcl_GetDoubleFromObj, Tcl_GetBooleanFromObj).

use rxc_engine::{Engine, Handle};
use rxc_model::*;
use rxc_tcl::{format_list, parse_list};

/// `Tcl_WrongNumArgs(interp, n, objv, msg)`
pub fn wrong_args(objv: &[String], n: usize, msg: &str) -> String {
    let mut s = String::from("wrong # args: should be \"");
    let words: Vec<&str> = objv.iter().take(n).map(String::as_str).collect();
    s.push_str(&words.join(" "));
    if !msg.is_empty() {
        if !words.is_empty() {
            s.push(' ');
        }
        s.push_str(msg);
    }
    s.push('"');
    s
}

/// `Tcl_GetIndexFromObj`: exact match or unique abbreviation (unless `exact`).
pub fn get_index(key: &str, table: &[&str], msg: &str, exact: bool) -> Result<usize, String> {
    let mut abbrev = 0;
    let mut idx = 0;
    for (i, t) in table.iter().enumerate() {
        if *t == key {
            return Ok(i);
        }
        if t.starts_with(key) {
            abbrev += 1;
            idx = i;
        }
    }
    if !exact && !key.is_empty() && abbrev == 1 {
        return Ok(idx);
    }
    let kind = if abbrev > 1 && !exact {
        "ambiguous"
    } else {
        "bad"
    };
    let mut s = format!("{kind} {msg} \"{key}\": must be ");
    let n = table.len();
    for (i, t) in table.iter().enumerate() {
        if i > 0 {
            if i == n - 1 {
                s.push_str(if n > 2 { ", or " } else { " or " });
            } else {
                s.push_str(", ");
            }
        }
        s.push_str(t);
    }
    Err(s)
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
}

/// Tcl integer syntax (decimal, 0x, 0o, 0b, with sign and surrounding spaces).
pub fn parse_int(s: &str) -> Option<i64> {
    let t = s.trim_matches(is_space);
    let (neg, body) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if body.is_empty() {
        return None;
    }
    let lower = body.to_ascii_lowercase();
    let (radix, digits) = if let Some(r) = lower.strip_prefix("0x") {
        (16, r.to_string())
    } else if let Some(r) = lower.strip_prefix("0o") {
        (8, r.to_string())
    } else if let Some(r) = lower.strip_prefix("0b") {
        (2, r.to_string())
    } else if lower.len() > 1 && lower.starts_with('0') && lower.chars().all(|c| c.is_ascii_digit())
    {
        (8, lower.get(1..).unwrap_or("").to_string())
    } else {
        (10, lower)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let v = i64::from_str_radix(&digits, radix).ok()?;
    Some(if neg { v.wrapping_neg() } else { v })
}

/// Tcl double syntax.
pub fn parse_double(s: &str) -> Option<f64> {
    if let Some(i) = parse_int(s) {
        return Some(i as f64);
    }
    let t = s.trim_matches(is_space);
    if t.is_empty() {
        return None;
    }
    let l = t.to_ascii_lowercase();
    let body = l.trim_start_matches(['+', '-']);
    if body.starts_with("inf") || body.starts_with("nan") {
        return match body {
            "inf" | "infinity" => Some(if l.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }),
            _ => None,
        };
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
    {
        return None;
    }
    t.parse::<f64>().ok()
}

/// `Tcl_GetIntFromObj` (32-bit).
pub fn get_int(s: &str) -> Result<i32, String> {
    match parse_int(s) {
        Some(v) if v >= i64::from(i32::MIN) && v <= i64::from(u32::MAX) => Ok(v as i32),
        Some(_) => Err("integer value too large to represent".into()),
        None => Err(format!("expected integer but got \"{s}\"")),
    }
}

/// `Tcl_GetDoubleFromObj`
pub fn get_double(s: &str) -> Result<f64, String> {
    parse_double(s).ok_or_else(|| format!("expected floating-point number but got \"{s}\""))
}

/// `Tcl_GetBooleanFromObj`
pub fn get_bool(s: &str) -> Result<bool, String> {
    let t = s.trim_matches(is_space);
    if let Some(d) = parse_double(t) {
        return Ok(d != 0.0);
    }
    let l = t.to_ascii_lowercase();
    let pre = |w: &str, min: usize| l.len() >= min && w.starts_with(l.as_str());
    if l.is_empty() {
        Err(format!("expected boolean value but got \"{s}\""))
    } else if pre("true", 1) || pre("yes", 1) || pre("on", 2) {
        Ok(true)
    } else if pre("false", 1) || pre("no", 1) || pre("off", 2) {
        Ok(false)
    } else {
        Err(format!("expected boolean value but got \"{s}\""))
    }
}

/// A Tcl list (error message as Tcl gives it).
pub fn list(s: &str) -> Result<Vec<String>, String> {
    parse_list(s).map_err(|e| e.message())
}

/// `Tcl_NewDoubleObj` string form (shortest round trip, as Tcl 8.6).
pub fn fmt_double(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Inf".into() } else { "-Inf".into() };
    }
    let e = format!("{f:e}");
    let Some((mant, exp)) = e.split_once('e') else {
        return e;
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
        out.push_str(&format!(
            "e{}{:02}",
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        ));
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
            out.push_str(digits.get(..ip).unwrap_or(""));
            out.push('.');
            out.push_str(digits.get(ip..).unwrap_or(""));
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

/// A float value as `Tcl_NewDoubleObj((double)f)`.
pub fn fmt_f32(f: f32) -> String {
    fmt_double(f as f64)
}

/// A handle as the C program prints it (`H%08lX`).
pub fn handle_str(h: Handle) -> String {
    format!("H{:08X}", h.0)
}

/// `Tcl_GetHandleFromObj` (non-hierarchical handles).
pub fn parse_handle(s: &str) -> Result<Handle, String> {
    let t = s.trim_start_matches(is_space);
    let Some(rest) = t.strip_prefix('H') else {
        return Err("handle is identified by leading H and hexidecimal value only".into());
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() {
        let shown: String = s.chars().take(50).collect();
        return Err(format!("expected handle but got \"{shown}\""));
    }
    let tail = rest.get(digits.len()..).unwrap_or("");
    let v = u64::from_str_radix(&digits, 16)
        .map_err(|_| "handle value too large to represent".to_string())?;
    if !tail.trim_matches(is_space).is_empty() {
        if tail.starts_with('/') {
            return Err("Bad component in hierarchical element handle.".into());
        }
        let shown: String = s.chars().take(50).collect();
        return Err(format!("expected handle but got \"{shown}\""));
    }
    Ok(Handle(v))
}

/// `SetHandleFromAny` with hierarchical handles: "H<inst>/H<inst>/.../H<element>"
/// names an element inside instances of the current object; the instances become the
/// hierarchical selection stack (`areawin->hierstack`, [`Engine::hierstack`]).
// Ported from xcircuit src/xcircuit.c (SetHandleFromAny)
pub fn parse_handle_hier(e: &mut Engine, s: &str) -> Result<Handle, String> {
    let t = s.trim_start_matches(is_space);
    let mut newstack: Vec<rxc_engine::InstRef> = Vec::new();
    let mut last = Handle(0);
    if t.contains('/') {
        let comps: Vec<&str> = t.split('/').collect();
        let n = comps.len();
        if n > 256 {
            return Err("Bad component in hierarchical element handle.".into());
        }
        for (k, c) in comps.iter().enumerate() {
            let Some(rest) = c.strip_prefix('H') else {
                return Err("handle is identified by leading H and hexidecimal value only".into());
            };
            let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            let shown: String = s.chars().take(50).collect();
            if digits.is_empty() {
                return Err(format!("expected handle but got \"{shown}\""));
            }
            let v = u64::from_str_radix(&digits, 16)
                .map_err(|_| "handle value too large to represent".to_string())?;
            let tail = rest.get(digits.len()..).unwrap_or("");
            if k + 1 < n {
                if !tail.is_empty() {
                    return Err(format!("expected handle but got \"{shown}\""));
                }
                let refinst = newstack.last().copied().unwrap_or(e.top);
                let refobj = e
                    .inst_obj(refinst)
                    .ok_or("Bad component in hierarchical element handle.")?;
                let h = Handle(v);
                let Some(i) = e.index_of(refobj, h) else {
                    return Err("Bad component in hierarchical element handle.".into());
                };
                let is_inst = e
                    .doc
                    .obj(refobj)
                    .and_then(|o| o.parts.get(i))
                    .is_some_and(|x| x.as_instance().is_some());
                if !is_inst {
                    return Err(
                        "Hierarchical element handle component is not an object instance.".into(),
                    );
                }
                newstack.push(rxc_engine::InstRef::Elem {
                    parent: refobj,
                    handle: h,
                });
            } else {
                if !tail.trim_matches(is_space).is_empty() {
                    return Err(format!("expected handle but got \"{shown}\""));
                }
                last = Handle(v);
            }
        }
    } else {
        last = parse_handle(s)?;
    }
    if !e.hierstack.is_empty() && newstack.last() != e.hierstack.last() {
        return Err("Attempt to select components in different objects.".into());
    }
    e.hierstack = newstack;
    Ok(last)
}

/// `GetPositionFromList`
pub fn get_position(s: &str, cursor: Point) -> Result<Point, String> {
    if s == "here" {
        return Ok(cursor);
    }
    let mut l = list(s)?;
    if l.len() == 1 {
        if let Ok(inner) = list(l.first().map(String::as_str).unwrap_or("")) {
            if inner.len() == 2 {
                l = inner;
            }
        }
    }
    if l.len() != 2 {
        return Err("list must contain x y positions".into());
    }
    let x = get_int(l.first().map(String::as_str).unwrap_or(""))?;
    let y = get_int(l.get(1).map(String::as_str).unwrap_or(""))?;
    Ok(Point::new(x as i16, y as i16))
}

const PART_TYPES: [&str; 21] = [
    "Text",
    "Subscript",
    "Superscript",
    "Normalscript",
    "Underline",
    "Overline",
    "No Line",
    "Tab Stop",
    "Tab Forward",
    "Tab Backward",
    "Half Space",
    "Quarter Space",
    "Return",
    "Font",
    "Font Scale",
    "Color",
    "Margin Stop",
    "Kern",
    "Parameter",
    "End Parameter",
    "Special",
];

/// `GetXCStringFromList`: a label string from its Tcl list form.
pub fn get_xcstring(s: &str, doc: &Doc) -> Result<Vec<StringPart>, String> {
    let objs = list(s)?;
    let mut out: Vec<StringPart> = Vec::new();
    let n = objs.len();
    for lobj in &objs {
        let parts = list(lobj)?;
        let first = parts.first().cloned().unwrap_or_default();
        let idx = PART_TYPES.iter().position(|t| *t == first);
        let tobj: String = match idx {
            None => {
                if n == 1 {
                    s.to_string()
                } else {
                    first.clone()
                }
            }
            Some(_) => {
                if parts.len() > 1 {
                    parts.get(1).cloned().unwrap_or_default()
                } else {
                    first.clone()
                }
            }
        };
        let idx = match idx {
            Some(i) => i,
            None => match out.last_mut() {
                Some(StringPart::Text(t)) => {
                    t.push(b' ');
                    t.extend_from_slice(tobj.as_bytes());
                    continue;
                }
                _ => 0,
            },
        };
        let part = match idx {
            0 => StringPart::Text(tobj.as_bytes().to_vec()),
            1 => StringPart::Subscript,
            2 => StringPart::Superscript,
            3 => StringPart::NormalScript,
            4 => StringPart::Underline,
            5 => StringPart::Overline,
            6 => StringPart::NoLine,
            7 => StringPart::TabStop,
            8 => StringPart::TabForward,
            9 => StringPart::TabBackward,
            10 => StringPart::HalfSpace,
            11 => StringPart::QtrSpace,
            12 => StringPart::Return(0),
            13 => match doc.font_index(&tobj) {
                Some(f) => StringPart::Font(f as i32),
                None => return Err("Bad font name".into()),
            },
            14 => StringPart::Scale(get_double(&tobj)? as f32),
            15 => StringPart::Color(DEFAULTCOLOR),
            16 => StringPart::MarginStop(get_int(&tobj)?),
            17 => {
                let k = list(&tobj)?;
                if k.len() != 2 {
                    return Err("Bad kern list:  need 2 values".into());
                }
                let a = get_int(k.first().map(String::as_str).unwrap_or(""))?;
                let b = get_int(k.get(1).map(String::as_str).unwrap_or(""))?;
                StringPart::Kern(a as i16, b as i16)
            }
            18 => StringPart::ParamStart(tobj.clone()),
            19 => StringPart::ParamEnd,
            // "Special" has no stringpart of its own in a label
            _ => StringPart::Text(Vec::new()),
        };
        out.push(part);
    }
    Ok(out)
}

/// `TclIndexToRGB`
pub fn index_to_rgb(doc: &Doc, c: i32) -> Option<String> {
    if c < 0 {
        return Some("Default".into());
    }
    let e = doc.colors.get(c as usize)?;
    Some(format!(
        "{} {} {}",
        e.red / 256,
        e.green / 256,
        e.blue / 256
    ))
}

/// `TclGetStringParts`: the Tcl list form of a label string.
pub fn string_parts(parts: &[StringPart], doc: &Doc) -> String {
    let mut l: Vec<String> = Vec::new();
    let pair = |a: &str, b: &str| format_list(&[a.to_string(), b.to_string()]);
    for p in parts {
        match p {
            StringPart::Text(t) => l.push(pair("Text", &String::from_utf8_lossy(t))),
            StringPart::ParamStart(k) => l.push(pair("Parameter", k)),
            StringPart::ParamEnd => l.push("End Parameter".into()),
            StringPart::Font(f) => {
                let n = usize::try_from(*f)
                    .ok()
                    .and_then(|i| doc.fonts.get(i))
                    .map(|f| f.psname.clone())
                    .unwrap_or_default();
                l.push(pair("Font", &n));
            }
            StringPart::Scale(s) => l.push(pair("Font Scale", &fmt_f32(*s))),
            StringPart::Kern(a, b) => l.push(pair("Kern", &format!("{a} {b}"))),
            StringPart::Color(c) => {
                if let Some(rgb) = index_to_rgb(doc, *c) {
                    l.push(pair("Color", &rgb));
                }
            }
            StringPart::MarginStop(w) => l.push(pair("Margin Stop", &w.to_string())),
            StringPart::TabStop => l.push("Tab Stop".into()),
            StringPart::TabForward => l.push("Tab Forward".into()),
            StringPart::TabBackward => l.push("Tab Backward".into()),
            StringPart::Return(f) => {
                if *f == 0 {
                    l.push("Return".into());
                }
            }
            StringPart::Subscript => l.push("Subscript".into()),
            StringPart::Superscript => l.push("Superscript".into()),
            StringPart::NormalScript => l.push("Normalscript".into()),
            StringPart::Underline => l.push("Underline".into()),
            StringPart::Overline => l.push("Overline".into()),
            StringPart::NoLine => l.push("No Line".into()),
            StringPart::HalfSpace => l.push("Half Space".into()),
            StringPart::QtrSpace => l.push("Quarter Space".into()),
        }
    }
    format_list(&l)
}

/// `ParseElementArguments`: `objv[1]` may be "selected", a handle or a list of handles
/// (which become the selection). `extra` is the number of arguments allowed beyond 2
/// (None = the C NULL `next`). Returns the index of the argument after the handle.
pub fn parse_element_args(
    e: &mut Engine,
    objv: &[String],
    extra: Option<usize>,
    mask: u16,
) -> Result<usize, String> {
    let ex = extra.unwrap_or(0);
    let objc = objv.len();
    if objc > 2 + ex || objc == 1 {
        return Err(wrong_args(
            objv,
            1,
            "[selected | <element_handle>] <option>",
        ));
    }
    let mut next = 1;
    let arg = objv.get(1).map(String::as_str).unwrap_or("");
    if arg == "selected" {
        return Ok(2);
    }
    let items = list(arg)?;
    if items.len() == 1 && parse_handle_hier(e, arg).is_err() {
        return Ok(1);
    }
    if items.is_empty() {
        return Err("No elements.".into());
    }
    let mut newsel = Vec::new();
    for it in &items {
        let h = parse_handle_hier(e, it)?;
        match e.part_number(h, mask) {
            Err(true) => {
                e.hierstack.clear();
                return Err("No such element exists.".into());
            }
            Err(false) => {}
            Ok(i) => {
                newsel.push(i);
                next = 2;
            }
        }
    }
    if newsel.is_empty() {
        e.unselect_all();
        return Err("No element matches required type.".into());
    }
    if newsel != e.sel {
        e.set_selection(newsel);
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_messages() {
        assert_eq!(
            get_index("dash", &["solid", "dashed"], "border style", false),
            Ok(1)
        );
        assert_eq!(
            get_index("x", &["a", "b", "c"], "option", false),
            Err("bad option \"x\": must be a, b, or c".into())
        );
        assert_eq!(
            get_index("x", &["a", "b"], "option", false),
            Err("bad option \"x\": must be a or b".into())
        );
        assert_eq!(
            get_index("s", &["set", "sel"], "option", false),
            Err("ambiguous option \"s\": must be set or sel".into())
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(get_int(" 12 "), Ok(12));
        assert_eq!(get_int("0x10"), Ok(16));
        assert_eq!(
            get_int("sideways"),
            Err("expected integer but got \"sideways\"".into())
        );
        assert_eq!(get_double("2.5"), Ok(2.5));
        assert_eq!(get_bool("off"), Ok(false));
        assert!(get_bool("maybe").is_err());
        assert_eq!(fmt_double(1.0), "1.0");
        assert_eq!(fmt_double(-1.5), "-1.5");
        assert_eq!(fmt_double(1e20), "1e+20");
        assert_eq!(fmt_double(1e-5), "1e-05");
        assert_eq!(fmt_f32(0.1), "0.10000000149011612");
    }

    #[test]
    fn handles_and_positions() {
        assert_eq!(parse_handle("H00000BAD"), Ok(Handle(0xbad)));
        assert!(parse_handle("100").is_err());
        assert!(parse_handle("Hzz").is_err());
        assert_eq!(handle_str(Handle(0x1000_0001)), "H10000001");
        assert_eq!(
            get_position("{10 20}", Point::new(0, 0)),
            Ok(Point::new(10, 20))
        );
        assert_eq!(get_position("here", Point::new(3, 4)), Ok(Point::new(3, 4)));
        assert_eq!(
            get_position("1 2 3", Point::new(0, 0)),
            Err("list must contain x y positions".into())
        );
        assert!(get_position("{a b}", Point::new(0, 0)).is_err());
        assert_eq!(
            wrong_args(&["x::a".into(), "b".into()], 1, "opt"),
            "wrong # args: should be \"x::a opt\""
        );
        assert_eq!(
            wrong_args(&["x::a".into()], 0, "opt"),
            "wrong # args: should be \"opt\""
        );
    }

    #[test]
    fn label_strings() {
        let doc = Doc::new();
        let s = get_xcstring("{Text a} Subscript {Text b}", &doc).unwrap();
        assert_eq!(
            s,
            vec![
                StringPart::Text(b"a".to_vec()),
                StringPart::Subscript,
                StringPart::Text(b"b".to_vec())
            ]
        );
        assert_eq!(string_parts(&s, &doc), "{Text a} Subscript {Text b}");
        let s = get_xcstring("{NoSuchPart x}", &doc).unwrap();
        assert_eq!(s, vec![StringPart::Text(b"{NoSuchPart x}".to_vec())]);
        assert_eq!(get_xcstring("", &doc).unwrap(), vec![]);
        assert_eq!(
            get_xcstring("{Font Nope}", &doc),
            Err("Bad font name".into())
        );
        assert_eq!(
            get_xcstring("33", &doc).unwrap(),
            vec![StringPart::Text(b"33".to_vec())]
        );
    }
}
