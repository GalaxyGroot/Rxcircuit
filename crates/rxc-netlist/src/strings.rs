// SPDX-License-Identifier: MIT
// Ported from xcircuit src/text.c (findstringpart, findtextinstring, stringlength, textprintsubnet, textprintnet, textcompx, pin_is_bus, break_up_bus, stringcomprelaxed)
//! Label-string operations of the netlister. They work on strings whose parameters
//! have already been spliced in ([`Cx::resolve`]), which is the sequence of parts the C
//! code visits with `nextstringpart`.

use crate::state::*;
use rxc_model::cfmt::{at, delimiter_end, find_delimiter, scan_int};
use rxc_model::*;

/// Text of a part, if it is a text part.
pub fn text_of(p: &StringPart) -> Option<&[u8]> {
    match p {
        StringPart::Text(t) => Some(t.as_slice()),
        _ => None,
    }
}

/// Character positions of a resolved string as `findstringpart` counts them: each text
/// byte is one position (part index, offset); every other part is one position
/// (part index, -1).
pub fn positions(r: &[StringPart]) -> Vec<(usize, i32)> {
    let mut v = Vec::new();
    for (i, p) in r.iter().enumerate() {
        match p {
            StringPart::Text(t) => {
                for k in 0..t.len() {
                    v.push((i, k as i32));
                }
            }
            _ => v.push((i, -1)),
        }
    }
    v
}

/// `findtextinstring`: (part index, offset) of the first text part containing `search`.
pub fn findtextinstring(r: &[StringPart], search: &[u8]) -> Option<(usize, usize)> {
    for (i, p) in r.iter().enumerate() {
        if let StringPart::Text(t) = p {
            if let Some(k) = find_sub(t, search) {
                return Some((i, k));
            }
        }
    }
    None
}

/// C `strstr`
pub fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// C `strcmp` result sign on byte strings.
pub fn strcmp(a: &[u8], b: &[u8]) -> i32 {
    match a.cmp(b) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// C `strncmp`
pub fn strncmp(a: &[u8], b: &[u8], n: usize) -> i32 {
    for i in 0..n {
        let (x, y) = (at(a, i), at(b, i));
        if x != y {
            return if x < y { -1 } else { 1 };
        }
        if x == 0 {
            return 0;
        }
    }
    0
}

/// `textcompx`: 0 if the text of `r` matches `text` (exactly, or as a prefix).
pub fn textcompx(r: &[StringPart], text: &[u8], exact: bool) -> i32 {
    let mut llen = text.len();
    let mut tptr = 0usize;
    let mut has_text = false;
    for p in r {
        if let StringPart::Text(s) = p {
            has_text = true;
            let slen = s.len().min(llen);
            llen -= slen;
            let rest = text.get(tptr..).unwrap_or(&[]);
            if !exact {
                let rv = strncmp(s, rest, slen);
                if rv != 0 {
                    return rv;
                }
                if llen == 0 {
                    return 0;
                }
            } else {
                let rv = strcmp(s, rest);
                if rv != 0 {
                    return rv;
                }
            }
            tptr += slen;
        }
    }
    if llen > 0 && !has_text {
        1
    } else {
        0
    }
}

/// `textcomp`
pub fn textcomp(r: &[StringPart], text: &[u8]) -> bool {
    textcompx(r, text, true) == 0
}

/// `textncomp`
pub fn textncomp(r: &[StringPart], text: &[u8]) -> bool {
    textcompx(r, text, false) == 0
}

/// `textprintsubnet` on printed text.
pub fn textprintsubnet(newstr: Vec<u8>, subnet: i32, buschar: u8) -> Vec<u8> {
    if subnet < 0 {
        return newstr;
    }
    match newstr.iter().position(|&c| c == buschar) {
        Some(bp) => {
            let endptr = find_delimiter(&newstr, bp);
            if bp == 0 {
                // sprintf(newstr, "%d", subnet): writes over the start of the string.
                let num = subnet.to_string().into_bytes();
                let mut out = newstr.clone();
                for (k, c) in num.iter().enumerate() {
                    if k < out.len() {
                        out[k] = *c;
                    } else {
                        out.push(*c);
                    }
                }
                // The terminator lands after the number.
                out.truncate(num.len());
                out
            } else {
                let mut out = newstr.get(..bp + 1).unwrap_or(&newstr).to_vec();
                out.extend_from_slice(subnet.to_string().as_bytes());
                out.extend_from_slice(newstr.get(endptr..).unwrap_or(&[]));
                out
            }
        }
        None => {
            let mut out = newstr;
            out.push(buschar);
            out.extend_from_slice(subnet.to_string().as_bytes());
            out.push(delimiter_end(buschar));
            out
        }
    }
}

/// `textprintnet`
pub fn textprintnet(prefix: &[u8], g: &GList, buschar: u8) -> Vec<u8> {
    let mut s = prefix.to_vec();
    if g.list.is_empty() {
        s.extend_from_slice(g.id.to_string().as_bytes());
    } else {
        s.extend_from_slice(
            g.list
                .first()
                .map(|b| b.netid)
                .unwrap_or(0)
                .to_string()
                .as_bytes(),
        );
        s.push(buschar);
        for (i, b) in g.list.iter().enumerate() {
            if i != 0 {
                s.push(b',');
            }
            s.extend_from_slice(b.subnetid.to_string().as_bytes());
        }
        s.push(delimiter_end(buschar));
    }
    s
}

/// `pin_is_bus`
pub fn pin_is_bus(r: &[StringPart], buschar: u8) -> bool {
    let mut found = false;
    for p in r {
        if let StringPart::Text(t) = p {
            if let Some(bp) = t.iter().position(|&c| c == buschar) {
                if at(t, bp + 1).is_ascii_digit() {
                    return true;
                }
                found = true;
            } else if found {
                return at(t, 0).is_ascii_digit();
            }
        }
    }
    false
}

/// Maximum number of subnets `break_up_bus` creates (a bound on untrusted input).
pub const MAX_SUBNETS: usize = 1 << 16;

/// The subnet list `break_up_bus` computes from printed bus text `tptr`, for the net
/// record `netlist`. Returns the list and the number of matched subnets.
pub fn break_up_bus_text(tptr: &[u8], netlist: &GList, buschar: u8) -> Option<(Vec<Bus>, i32)> {
    let buspos = tptr.iter().position(|&c| c == buschar)?;
    let mut netstart = if netlist.list.is_empty() {
        netlist.id
    } else {
        0
    };
    let busend = find_delimiter(tptr, buspos);
    let endc = at(tptr, busend);
    let mut out: Vec<Bus> = Vec::new();
    let mut matched = 0;
    let mut istart: i32 = -1;
    let mut iend: i32 = 0;
    let mut busptr = buspos + 1;
    while busptr < busend {
        match scan_int(tptr, busptr) {
            Some(v) => iend = v.value,
            None => {
                // sscanf returns 0 (no conversion) unless only whitespace remains (EOF).
                let j = rxc_model::cfmt::skip_all_ws(tptr, busptr);
                if at(tptr, j) != 0 {
                    break;
                }
            }
        }
        loop {
            let c = at(tptr, busptr);
            if c == b':' || c == b'-' || c == b',' || c == endc {
                break;
            }
            busptr += 1;
        }
        let c = at(tptr, busptr);
        if c == b':' || c == b'-' {
            istart = iend;
        } else {
            if istart < 0 {
                istart = iend;
            }
            let mut i = istart;
            loop {
                if out.len() >= MAX_SUBNETS {
                    break;
                }
                let mut sb = Bus {
                    netid: 0,
                    subnetid: i,
                };
                if netstart > 0 {
                    sb.netid = netstart;
                    netstart += 1;
                    matched += 1;
                } else if let Some(jb) = netlist.list.iter().find(|b| b.subnetid == i) {
                    matched += 1;
                    sb.netid = jb.netid;
                }
                out.push(sb);
                if i == iend {
                    break;
                } else if istart > iend {
                    i -= 1;
                } else {
                    i += 1;
                }
            }
            istart = -1;
        }
        busptr += 1;
    }
    Some((out, matched))
}

impl Cx<'_> {
    /// `stringcomprelaxed`: 0 if the strings match (bus subscripts ignored).
    pub fn stringcomprelaxed(&self, r1: &[StringPart], r2: &[StringPart]) -> i32 {
        let buschar = self.doc.buschar;
        let mut font1 = match r1.first() {
            Some(StringPart::Font(f)) => self.is_symbol_font(*f),
            _ => false,
        };
        let mut font2 = match r2.first() {
            Some(StringPart::Font(f)) => self.is_symbol_font(*f),
            _ => false,
        };
        let (mut i1, mut i2) = (0usize, 0usize);
        let mut in_bus = 0;
        let mut inbus_match = true;
        let is_tx = |p: &StringPart| matches!(p, StringPart::Text(_) | StringPart::Overline);
        while i1 < r1.len() || i2 < r2.len() {
            while let Some(p) = r1.get(i1) {
                if is_tx(p) {
                    break;
                }
                if let StringPart::Font(f) = p {
                    font1 = self.is_symbol_font(*f);
                }
                i1 += 1;
            }
            while let Some(p) = r2.get(i2) {
                if is_tx(p) {
                    break;
                }
                if let StringPart::Font(f) = p {
                    font2 = self.is_symbol_font(*f);
                }
                i2 += 1;
            }
            let (Some(p1), Some(p2)) = (r1.get(i1), r2.get(i2)) else {
                break;
            };
            if font1 != font2 {
                return 1;
            }
            match (p1, p2) {
                (StringPart::Text(s1), StringPart::Text(s2)) => {
                    let mut matched = false;
                    if in_bus == 1 {
                        let mc = delimiter_end(buschar);
                        if let Some(bpos) = s1.iter().position(|&c| c == mc) {
                            if s2.len() > bpos && s1.get(bpos..) == s2.get(bpos..) {
                                in_bus = 2;
                                matched = true;
                            } else {
                                return 1;
                            }
                        } else if inbus_match && s1 != s2 {
                            inbus_match = false;
                        }
                    } else if s1 == s2 {
                        matched = true;
                    }
                    if !matched {
                        match s1.iter().position(|&c| c == buschar) {
                            Some(bp) if strncmp(s1, s2, bp + 1) == 0 => in_bus = 1,
                            _ => return 1,
                        }
                    }
                }
                (StringPart::Overline, StringPart::Overline) => {}
                _ => return 1,
            }
            i1 += 1;
            i2 += 1;
        }
        // One string continues after the other ends, or an unclosed bus did not match.
        if i1 < r1.len() || i2 < r2.len() || (in_bus == 1 && !inbus_match) {
            1
        } else {
            0
        }
    }

    /// `break_up_bus`: the subnets of a label in bus notation, in the static record
    /// (`Netlister::bus_static`), or None.
    pub fn break_up_bus(&mut self, blab: LabRef, inst: Option<InstRef>, netlist: G) -> Option<G> {
        let r = self.resolve_label(blab, inst);
        let buschar = self.doc.buschar;
        if !pin_is_bus(&r, buschar) {
            return None;
        }
        let nl = self.g(netlist);
        let st = self.n.bus_static;
        if let Some(s) = self.gm(st) {
            s.list.clear();
        }
        let tptr = rxc_model::params::textprint_resolved(&r);
        let res = break_up_bus_text(&tptr, &nl, buschar);
        match res {
            None => {
                self.msg("Error:  Bus specification has no start delimiter!");
                None
            }
            Some((list, matched)) => {
                if let Some(s) = self.gm(st) {
                    s.list = list;
                }
                if matched == 0 {
                    None
                } else {
                    Some(st)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subnet_print() {
        assert_eq!(
            textprintsubnet(b"data(0:3)".to_vec(), 2, b'('),
            b"data(2)".to_vec()
        );
        assert_eq!(textprintsubnet(b"a".to_vec(), 2, b'('), b"a(2)".to_vec());
        assert_eq!(textprintsubnet(b"(1:3)".to_vec(), 2, b'('), b"2".to_vec());
        assert_eq!(textprintsubnet(b"a".to_vec(), -1, b'('), b"a".to_vec());
    }

    #[test]
    fn net_print() {
        assert_eq!(textprintnet(b"int", &GList::net(5), b'('), b"int5".to_vec());
        let g = GList {
            id: 0,
            list: vec![
                Bus {
                    netid: 7,
                    subnetid: 0,
                },
                Bus {
                    netid: 8,
                    subnetid: 1,
                },
            ],
        };
        assert_eq!(textprintnet(b"ext", &g, b'('), b"ext7(0,1)".to_vec());
    }

    #[test]
    fn bus_breakup() {
        let (l, m) = break_up_bus_text(b"d(0:2)", &GList::net(10), b'(').unwrap_or_default();
        assert_eq!(m, 3);
        assert_eq!(
            l.iter().map(|b| (b.netid, b.subnetid)).collect::<Vec<_>>(),
            vec![(10, 0), (11, 1), (12, 2)]
        );
        let (l, _) = break_up_bus_text(b"d(3,1)", &GList::net(1), b'(').unwrap_or_default();
        assert_eq!(l.iter().map(|b| b.subnetid).collect::<Vec<_>>(), vec![3, 1]);
        assert!(break_up_bus_text(b"d", &GList::net(1), b'(').is_none());
        // Huge ranges are bounded.
        let (l, _) =
            break_up_bus_text(b"d(0:2000000000)", &GList::net(1), b'(').unwrap_or_default();
        assert!(l.len() <= MAX_SUBNETS);
    }

    /// Deterministic fuzz: arbitrary bytes through the bus and name parsers never panic
    /// and stay bounded.
    #[test]
    fn fuzz_bus_parsers() {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let alphabet = b"()[]{}<>:-,0123456789ab \\!\x00\xff";
        for _ in 0..20000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let len = (x % 24) as usize;
            let mut s = Vec::with_capacity(len);
            let mut y = x;
            for _ in 0..len {
                y = y
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                s.push(alphabet[(y >> 33) as usize % alphabet.len()]);
            }
            let g = GList {
                id: (x % 7) as i32 - 3,
                list: vec![Bus {
                    netid: 4,
                    subnetid: 1,
                }],
            };
            for nl in [GList::net((x % 5) as i32), g] {
                if let Some((l, _)) = break_up_bus_text(&s, &nl, b'(') {
                    assert!(l.len() <= MAX_SUBNETS);
                }
            }
            let _ = textprintsubnet(s.clone(), (x % 4) as i32 - 1, b'[');
            let r = vec![
                StringPart::Font(0),
                StringPart::Text(s.clone()),
                StringPart::Overline,
            ];
            let _ = pin_is_bus(&r, b'(');
            let _ = textncomp(&r, &s);
            let _ = positions(&r);
            let _ = findtextinstring(&r, b":");
        }
    }

    #[test]
    fn compares() {
        let r = vec![StringPart::Font(0), StringPart::Text(b"spice:M1".to_vec())];
        assert!(textncomp(&r, b"spice"));
        assert!(!textncomp(&r, b"sim"));
        assert!(textcomp(&[StringPart::Text(b"?".to_vec())], b"?"));
        assert_eq!(positions(&r).len(), 9);
    }
}
