// SPDX-License-Identifier: MIT
//! Margin stops: automatic line breaks for labels with a `{w MR}` width limit.
//! Ported from xcircuit src/text.c (CheckMarginStop, RemoveMarginNewlines,
//! InsertMarginNewlines, findstringpart, splitstring) and the `dostop` part of ULength.
//!
//! Works on the label's own parts. Labels whose text after the margin stop comes from a
//! parameter are left unchanged (the C code would split the parameter's string).

use crate::{ulength_parts_stop, TextExtents};
use rxc_model::*;

/// Position bookkeeping as `findstringpart`: (part index, offset in a text part or -1).
fn findstringpart(parts: &[StringPart], tpos: i32) -> Option<(usize, i32)> {
    let mut testpos = 0i32;
    for (i, p) in parts.iter().enumerate() {
        let mut locpos = -1;
        if let StringPart::Text(t) = p {
            let tl = t.len() as i32;
            if testpos + tl > tpos {
                return Some((i, tpos - testpos));
            }
            testpos += tl - 1;
        }
        if testpos >= tpos {
            locpos = -1;
            return Some((i, locpos));
        }
        let _ = locpos;
        testpos += 1;
    }
    None
}

/// `splitstring`: split the text part holding position `tpos`; returns the index of the
/// first half (or of the part itself if no split was needed).
fn splitstring(parts: &mut Vec<StringPart>, tpos: i32) -> Option<usize> {
    let (i, locpos) = findstringpart(parts, tpos)?;
    if locpos > 0 {
        if let Some(StringPart::Text(t)) = parts.get_mut(i) {
            let lp = (locpos as usize).min(t.len());
            let rest = t.split_off(lp);
            let first = std::mem::replace(t, rest);
            parts.insert(i, StringPart::Text(first));
        }
    }
    Some(i)
}

/// `RemoveMarginNewlines`: drop automatic line breaks.
pub fn remove_margin_newlines(parts: &mut Vec<StringPart>) {
    parts.retain(|p| !matches!(p, StringPart::Return(f) if *f != 0));
}

/// `InsertMarginNewlines`
pub fn insert_margin_newlines(doc: &Doc, parts: &mut Vec<StringPart>) {
    let mut margin = 0;
    let mut strpos = 0i32;
    let mut lastseg = 0usize;
    for (i, p) in parts.iter().enumerate() {
        match p {
            StringPart::MarginStop(w) => {
                margin = *w;
                strpos += 1;
            }
            StringPart::Text(t) => strpos += t.len() as i32,
            _ => strpos += 1,
        }
        if margin > 0 {
            lastseg = i;
            break;
        }
    }
    if margin == 0 {
        return;
    }
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 100_000 {
            break;
        }
        let Some((mut idx, _locpos)) = findstringpart(parts, strpos) else {
            break;
        };
        match parts.get(idx).cloned() {
            Some(StringPart::Text(t)) => {
                let mut slen = t.len() as i32;
                while slen > 0 && t.get((slen - 1) as usize) == Some(&b' ') {
                    slen -= 1;
                }
                let mut ext: TextExtents = ulength_parts_stop(doc, parts, strpos + slen);
                if ext.width as i32 > margin {
                    let mut savelen = 0;
                    while slen > 0 && ext.width as i32 > margin {
                        while slen > 0 && t.get((slen - 1) as usize) != Some(&b' ') {
                            slen -= 1;
                        }
                        while slen > 0 && t.get((slen - 1) as usize) == Some(&b' ') {
                            slen -= 1;
                            savelen = slen;
                        }
                        ext = ulength_parts_stop(doc, parts, strpos + slen - 1);
                    }
                    if savelen > slen {
                        slen = savelen;
                    }
                    if slen > 0 {
                        while slen > 0 && t.get(slen as usize) == Some(&b' ') {
                            slen += 1;
                        }
                        if let Some(first) = splitstring(parts, strpos + slen) {
                            idx = first + 1;
                        }
                    }
                    let last_is_return = matches!(parts.get(lastseg), Some(StringPart::Return(_)));
                    if slen > 0 || !last_is_return {
                        let at = idx.min(parts.len());
                        parts.insert(at, StringPart::Return(1));
                        idx = at;
                        strpos += slen;
                    } else {
                        strpos += t.len() as i32;
                    }
                } else {
                    strpos += t.len() as i32;
                }
            }
            Some(StringPart::MarginStop(w)) => {
                margin = w;
                strpos += 1;
            }
            Some(_) => strpos += 1,
            None => break,
        }
        lastseg = idx;
    }
}

/// `CheckMarginStop`: re-break a label that has a margin stop and is wider than it.
pub fn check_margin_stop(doc: &Doc, label: &mut Label, force: bool) {
    let margin = label.string.iter().find_map(|p| match p {
        StringPart::MarginStop(w) if *w > 0 => Some(*w),
        _ => None,
    });
    match margin {
        Some(m) => {
            if label
                .string
                .iter()
                .any(|p| matches!(p, StringPart::ParamStart(_)))
            {
                return;
            }
            let ext = ulength_parts_stop(doc, &label.string, 0);
            if force || ext.maxwidth > m {
                remove_margin_newlines(&mut label.string);
                insert_margin_newlines(doc, &mut label.string);
            }
        }
        None => remove_margin_newlines(&mut label.string),
    }
}
