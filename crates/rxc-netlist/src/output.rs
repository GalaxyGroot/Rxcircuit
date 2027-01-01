// SPDX-License-Identifier: MIT
// Ported from xcircuit src/netlist.c (nettopin, makelocalpins, clearlocalpins, samepart, devflatindex, convert_to_b36, devindex, geninfolist, parseinfo, writedevice, writeflat, topflat, writesubcircuit, resolve_devnames, resolve_devindex, resolve_indices, clear_indices, writehierarchy, writepcb, outputpcb, check_included, append_included), src/parameter.c (psubstitute, resolveparams)
//! Netlist output: info-label parsing and the SPICE, sim and PCB writers.

use crate::index::Numbers;
use crate::state::*;
use crate::strings::*;
use rxc_model::cfmt::{at, is_space, scan_int};
use rxc_model::params::{find_param, match_param, textprint_resolved};
use rxc_model::*;

/// `convert_to_b36`
pub fn convert_to_b36(number: u32) -> u32 {
    let mut tmp = number;
    let mut b = (tmp / 10000).wrapping_mul(1_679_616);
    tmp %= 10000;
    b = b.wrapping_add((tmp / 1000) * 46656);
    tmp %= 1000;
    b = b.wrapping_add((tmp / 100) * 1296);
    tmp %= 100;
    b.wrapping_add((tmp / 10) * 36 + tmp % 10)
}

/// The number that [`convert_to_b36`] makes `b` of, if there is one.
fn from_b36(b: u32) -> u32 {
    (b / 1_679_616) * 10000
        + (b / 46656 % 36) * 1000
        + (b / 1296 % 36) * 100
        + (b / 36 % 36) * 10
        + b % 36
}

/// `strtol(s, &end, 36)`: (value, index of the first unparsed byte).
pub fn strtol36(s: &[u8]) -> (i64, usize) {
    let mut i = 0;
    while is_space(at(s, i)) {
        i += 1;
    }
    let mut neg = false;
    if at(s, i) == b'+' || at(s, i) == b'-' {
        neg = at(s, i) == b'-';
        i += 1;
    }
    let digit = |c: u8| -> Option<i64> {
        match c {
            b'0'..=b'9' => Some((c - b'0') as i64),
            b'a'..=b'z' => Some((c - b'a') as i64 + 10),
            b'A'..=b'Z' => Some((c - b'A') as i64 + 10),
            _ => None,
        }
    };
    let start = i;
    let mut v: i64 = 0;
    let mut over = false;
    while let Some(d) = digit(at(s, i)) {
        match v.checked_mul(36).and_then(|x| x.checked_add(d)) {
            Some(n) => v = n,
            None => over = true,
        }
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    let v = if over {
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
    (v, i)
}

/// One entry of `geninfolist`.
struct Info {
    label: LabRef,
    j: i32,
}

/// The PCB net table (`struct Ptab`); `nets[0]` is the head of the translation stack.
#[derive(Clone, Debug)]
pub struct Ptab {
    pub cschem: ObjId,
    pub nets: Vec<Vec<i32>>,
    /// Head first.
    pub pins: Vec<Vec<u8>>,
}

/// The table in C list order is the reverse of creation order; entries are pushed.
#[derive(Default)]
pub struct PTable {
    pub tabs: Vec<Ptab>,
}

impl PTable {
    /// Indices in list order (head first).
    fn order(&self) -> Vec<usize> {
        (0..self.tabs.len()).rev().collect()
    }

    fn head_has(t: &Ptab, net: i32) -> bool {
        t.nets.first().is_some_and(|h| h.contains(&net))
    }

    fn find(&self, net: i32) -> Option<usize> {
        self.order()
            .into_iter()
            .find(|&i| self.tabs.get(i).is_some_and(|t| Self::head_has(t, net)))
    }

    fn push(&mut self, cschem: ObjId, net: i32) -> usize {
        self.tabs.push(Ptab {
            cschem,
            nets: vec![vec![net]],
            pins: Vec::new(),
        });
        self.tabs.len() - 1
    }

    fn add_net(&mut self, cschem: ObjId, net: i32) {
        if self.find(net).is_none() {
            self.push(cschem, net);
        }
    }
}

/// Condition under which a table entry takes part in push/pop (non-global nets).
fn pushable(t: &Ptab) -> bool {
    match t.nets.first() {
        None => false,
        Some(h) => h.first().is_some_and(|&n| n >= 0) || h.is_empty(),
    }
}

fn starts(s: &[u8], p: &[u8]) -> bool {
    s.len() >= p.len() && s.get(..p.len()) == Some(p)
}

impl Cx<'_> {
    // ----- pins and names ------------------------------------------------------------

    /// `nettopin`: the string naming net `netid` in `cschem` (None: no string). With no
    /// prefix (hierarchical netlists) this is a label's string, possibly a new temporary
    /// label; with a prefix (flat netlists) it is plain text.
    pub fn nettopin(
        &mut self,
        netid: i32,
        cschem: ObjId,
        prefix: Option<&[u8]>,
    ) -> Option<Vec<StringPart>> {
        let buschar = self.doc.buschar;
        let Some(prefix) = prefix else {
            match self.net_to_label(netid, cschem) {
                Some(l) => {
                    if !self.label_font_first(l) {
                        if let Some(t) = self.temp_text(l) {
                            if let Some(v) = scan_int(&t, 3) {
                                if v.value != netid {
                                    let pre: Vec<u8> = t.iter().take(3).copied().collect();
                                    self.set_temp_text(
                                        l,
                                        textprintnet(&pre, &GList::net(netid), buschar),
                                    );
                                }
                            }
                        }
                    }
                    return Some(self.label_str(l).to_vec());
                }
                None => {
                    let pinpos = self.net_to_position(netid, cschem);
                    let g = self.newg(GList::net(netid));
                    let l = self.new_tmp_pin(cschem, pinpos, None, b"int", g)?;
                    let lab = self.lent(l).map(|e| e.label)?;
                    return Some(self.label_str(lab).to_vec());
                }
            }
        };
        if let Some(nn) = self
            .on(cschem)
            .and_then(|x| x.netnames.iter().find(|n| n.netid == netid))
        {
            if !nn.localpin.is_empty() {
                return Some(nn.localpin.clone());
            }
        }
        let snew = match self.net_to_label(netid, cschem) {
            Some(l) => {
                let s = self.label_str(l).to_vec();
                self.textprint(&s, None)
            }
            None => format!("int{netid}").into_bytes(),
        };
        let newtext = if netid < 0 {
            snew
        } else {
            let mut v = prefix.to_vec();
            v.extend_from_slice(&snew);
            v
        };
        Some(vec![StringPart::Text(newtext)])
    }

    /// `textprintsubnet(nettopin(...), inst, subnet)`
    fn pinprint(
        &mut self,
        ppin: Option<Vec<StringPart>>,
        inst: Option<InstRef>,
        subnet: i32,
    ) -> Vec<u8> {
        let t = match ppin {
            Some(p) => self.textprint(&p, inst),
            None => Vec::new(),
        };
        textprintsubnet(t, subnet, self.doc.buschar)
    }

    /// `makelocalpins`
    fn makelocalpins(&mut self, cschem: ObjId, clist: usize, prefix: &[u8]) {
        let Some(call) = self.call(clist).cloned() else {
            return;
        };
        let callobj = call.callobj;
        let mut loc: Option<(i32, Vec<StringPart>)> = None;
        for port in &call.ports {
            if let Some(pl) = self
                .ports(callobj)
                .into_iter()
                .find(|p| p.portid == port.portid)
            {
                let pin = self
                    .nettopin(port.netid, cschem, Some(prefix))
                    .unwrap_or_default();
                loc = Some((pl.netid, pin));
            }
            let Some((locnet, locpin)) = loc.clone() else {
                continue;
            };
            let exists = self
                .on(callobj)
                .is_some_and(|x| x.netnames.iter().any(|n| n.netid == locnet));
            if !exists {
                self.onm(callobj).netnames.insert(
                    0,
                    Netname {
                        netid: locnet,
                        localpin: locpin,
                    },
                );
            }
        }
    }

    fn clearlocalpins(&mut self, cschem: ObjId) {
        self.onm(cschem).netnames.clear();
    }

    /// `PortToLabel`
    pub(crate) fn port_to_label(&self, inst: InstRef, portno: i32) -> Option<LabRef> {
        let thisobj = self.inst_obj(inst)?;
        let pobj = match (self.schemtype(thisobj), self.symschem(thisobj)) {
            (SYMBOL, Some(s)) => s,
            _ => thisobj,
        };
        let port = self.ports(pobj).into_iter().find(|p| p.portid == portno)?;
        self.net_to_label(port.netid, thisobj)
    }

    /// `samepart`
    fn samepart(&mut self, c1: usize, c2: usize) -> bool {
        let (Some(a), Some(b)) = (self.call(c1).cloned(), self.call(c2).cloned()) else {
            return false;
        };
        if a.callobj != b.callobj {
            return false;
        }
        let mut rv = false;
        for port in &a.ports {
            let Some(plab) = self.port_to_label(a.callinst, port.portid) else {
                continue;
            };
            let s = self.label_str(plab).to_vec();
            let p1 = self.textprint(&s, Some(a.callinst));
            let p2 = self.textprint(&s, Some(b.callinst));
            if p1 == p2 {
                rv = true;
            }
        }
        rv
    }

    // ----- device indices ------------------------------------------------------------

    /// `devflatindex`
    fn devflatindex(&mut self, devname: &[u8]) -> u32 {
        for (n, idx) in self.n.flatrecord.iter_mut() {
            if n.as_slice() == devname {
                *idx = idx.wrapping_add(1);
                return *idx;
            }
        }
        self.n.flatrecord.insert(0, (devname.to_vec(), 1));
        1
    }

    /// The device name of a call, without leading space.
    pub(crate) fn call_devname<'a>(&'a self, c: &'a Call) -> &'a [u8] {
        let n = match &c.devname {
            Some(d) => d,
            None => self.doc.name(c.callobj).as_bytes(),
        };
        let k = n.iter().position(|&b| !is_space(b)).unwrap_or(n.len());
        n.get(k..).unwrap_or(&[])
    }

    /// The numbers of the devices called `devname` in `from`.
    fn numbers_in_use(&self, from: ObjId, devname: &[u8]) -> Numbers {
        let calls = self.on(from).map_or(&[][..], |x| &x.calls);
        let mut n = Numbers {
            from,
            devname: devname.to_vec(),
            taken: vec![false; calls.len() + 1],
            start: 1,
            lasting: true,
        };
        for c in calls.iter().filter_map(|&c| self.call(c)) {
            // a device without a number (-1) is in nobody's way
            if c.devindex < 0 || self.call_devname(c) != devname {
                continue;
            }
            let index = c.devindex as u32;
            let number = from_b36(index);
            if convert_to_b36(number) == index {
                if let Some(t) = n.taken.get_mut(number as usize) {
                    *t = true;
                }
            }
            // the C code compares the encoded number here: "A" passes for 10
            if index == n.start {
                n.start += 1;
            }
            if (10..36).contains(&index) {
                n.lasting = false;
            }
        }
        n
    }

    /// `devindex`
    fn devindex(&mut self, cfrom: Option<ObjId>, clist: usize) -> u32 {
        let Some(from) = cfrom.filter(|&c| self.has_calls(c)) else {
            return 0;
        };
        let known = self.found.numbers.take();
        let Some(cl) = self.call(clist) else {
            return 0;
        };
        if cl.devindex >= 0 {
            let index = cl.devindex as u32;
            self.found.numbers = known;
            return index;
        }
        let devname = self.call_devname(cl);
        let mut n = known
            .filter(|n| n.from == from && n.devname == devname)
            .unwrap_or_else(|| self.numbers_in_use(from, devname));
        let mut b36 = convert_to_b36(n.start);
        while let Some(&taken) = n.taken.get(n.start as usize) {
            b36 = convert_to_b36(n.start);
            if !taken {
                break;
            }
            n.start += 1;
        }
        let objindex = n.start;
        // not with `callm`, which drops the numbers
        if let Some(c) = self.n.calls.get_mut(clist) {
            c.devindex = b36 as i32;
        }
        if let Some(t) = n.taken.get_mut(objindex as usize) {
            *t = true;
        }
        self.found.numbers = Some(n).filter(|n| n.lasting);
        objindex
    }

    /// `geninfolist`
    fn geninfolist(&mut self, cschem: ObjId, cinst: InstRef, mode: &[u8]) -> Vec<Info> {
        let mut list: Vec<Info> = Vec::new();
        let mut vmax = 0;
        for i in 0..self.nparts(cschem) {
            let Some(l) = self.part(cschem, i).and_then(|e| e.as_label()) else {
                continue;
            };
            if l.pin != INFO {
                continue;
            }
            let label = LabRef::Obj(cschem, i);
            let r = self.resolve_label(label, Some(cinst));
            if !textncomp(&r, mode) {
                continue;
            }
            let (p, locpos): (usize, i64) = if mode.is_empty() {
                match findtextinstring(&r, b":") {
                    Some((p, k)) => (p, k as i64 - 1),
                    None => (0, -2),
                }
            } else {
                match positions(&r).get(mode.len()) {
                    Some(&(p, k)) => (p, k as i64),
                    None => continue, // findstringpart returns NULL (C would crash)
                }
            };
            if locpos < 0 {
                continue;
            }
            let t = r.get(p).and_then(text_of).unwrap_or(&[]);
            let strt = (locpos + 1) as usize;
            let j;
            if at(t, strt) != b':' {
                match scan_int(t, strt) {
                    Some(v) => j = v.value,
                    None => continue,
                }
                if j < 0 {
                    continue;
                }
                if j >= vmax {
                    vmax = j + 1;
                }
            } else {
                vmax += 1;
                j = vmax;
            }
            let pos = list.iter().position(|x| x.j >= j).unwrap_or(list.len());
            list.insert(pos, Info { label, j });
        }
        list
    }

    /// `parseinfo`
    pub fn parseinfo(
        &mut self,
        cfrom: Option<ObjId>,
        cthis: ObjId,
        clist: usize,
        prefix: Option<&[u8]>,
        mode: &[u8],
        autonumber: bool,
        no_output: bool,
    ) -> Option<Vec<u8>> {
        let mut is_flat = false;
        let mut locmode = mode;
        if starts(mode, b"flat") || starts(mode, b"pseu") {
            locmode = mode.get(4..).unwrap_or(&[]);
            is_flat = true;
        }
        let do_update = !locmode.is_empty();
        let callinst = self.call(clist)?.callinst;
        let infolist = self.geninfolist(cthis, callinst, locmode);
        let cschem = cthis;
        let mut sout: Vec<u8> = Vec::new();
        let mut key: Option<String> = None;
        let (mut is_symbol, mut is_iso) = (false, false);
        let ninfo = infolist.len();
        for (idx, info) in infolist.iter().enumerate() {
            let cinst = callinst;
            let r = self.resolve_label(info.label, Some(cinst));
            let pos = positions(&r);
            let slen = pos.len();
            let mut i = 1;
            while i < slen {
                if let Some(&(p, lp)) = pos.get(i) {
                    if lp >= 0 && at(r.get(p).and_then(text_of).unwrap_or(&[]), lp as usize) == b':'
                    {
                        break;
                    }
                }
                i += 1;
            }
            i += 1;
            while i < slen {
                let Some(&(p, lp)) = pos.get(i) else { break };
                if lp < 0 {
                    match r.get(p) {
                        Some(StringPart::ParamStart(k)) => key = Some(k.clone()),
                        Some(StringPart::ParamEnd) => key = None,
                        Some(StringPart::Return(_)) => sout.push(b'\n'),
                        Some(StringPart::TabForward) => sout.push(b'\t'),
                        Some(StringPart::Font(f)) => {
                            is_symbol = self.is_symbol_font(*f);
                            is_iso = self.is_isolatin1(*f);
                        }
                        _ => {}
                    }
                    i += 1;
                    continue;
                }
                let t: Vec<u8> = r.get(p).and_then(text_of).unwrap_or(&[]).to_vec();
                let mut strt = lp as usize;
                if at(&t, strt) == b'%' {
                    let mut is_quoted = false;
                    strt += 1;
                    i += 1;
                    match at(&t, strt) {
                        b'%' => sout.push(b'%'),
                        b'r' => sout.push(b'\n'),
                        b't' => sout.push(b'\t'),
                        b'i' => {
                            if self.call(clist).is_some_and(|c| c.devname.is_none()) {
                                let s = sout.clone();
                                if let Some(c) = self.callm(clist) {
                                    c.devname = Some(s);
                                }
                            }
                            if do_update {
                                let newindex = if is_flat {
                                    let dn = self
                                        .call(clist)
                                        .and_then(|c| c.devname.clone())
                                        .unwrap_or_default();
                                    self.devflatindex(&dn)
                                } else {
                                    self.devindex(cfrom, clist)
                                };
                                sout.extend_from_slice(d36a(newindex as i32 as i64).as_bytes());
                            }
                        }
                        b'N' => sout.extend_from_slice(self.name(cschem).as_bytes()),
                        b'n' => {
                            let n = self.name(cschem);
                            let s = match n.find("::") {
                                Some(k) => n.get(k + 2..).unwrap_or("").to_string(),
                                None => n,
                            };
                            sout.extend_from_slice(s.as_bytes());
                        }
                        b'x' => {
                            let x = self.inst(cinst).map(|i| i.position.x).unwrap_or(0);
                            sout.extend_from_slice(x.to_string().as_bytes());
                        }
                        b'y' => {
                            let y = self.inst(cinst).map(|i| i.position.y).unwrap_or(0);
                            sout.extend_from_slice(y.to_string().as_bytes());
                        }
                        c @ (b'F' | b'f') => {
                            if !no_output {
                                let include_once = c == b'F';
                                let rest = r.get(p..).unwrap_or(&[]).to_vec();
                                let snew = self.textprint(&rest, Some(cinst));
                                let mut k = 0;
                                let mut found = false;
                                while at(&snew, k) != 0 {
                                    if at(&snew, k) == b'%' {
                                        let n = at(&snew, k + 1);
                                        if (include_once && n == b'F')
                                            || (!include_once && n == b'f')
                                        {
                                            found = true;
                                            break;
                                        }
                                    }
                                    k += 1;
                                }
                                if found {
                                    k += 2;
                                    if at(&snew, k) == b'"' {
                                        k += 1;
                                    }
                                    if at(&snew, k) != b'"' && at(&snew, k) != 0 {
                                        let mut f = k + 1;
                                        while at(&snew, f) != 0
                                            && !is_space(at(&snew, f))
                                            && at(&snew, f) != b'"'
                                        {
                                            f += 1;
                                        }
                                        let fname = snew.get(k..f).unwrap_or(&[]).to_vec();
                                        i = slen;
                                        self.include_file(&fname, include_once, &mut sout);
                                    }
                                }
                            }
                        }
                        b'p' => {
                            strt += 1;
                            if at(&t, strt) == b'"' {
                                is_quoted = true;
                                strt += 1;
                                i += 1;
                            }
                            if at(&t, strt) != b'"' && at(&t, strt) != 0 {
                                let mut f = strt + 1;
                                while at(&t, f) != 0 && !is_space(at(&t, f)) && at(&t, f) != b'"' {
                                    f += 1;
                                }
                                let pname = t.get(strt..f).unwrap_or(&[]).to_vec();
                                i += f - strt;
                                if is_quoted {
                                    i += 1;
                                }
                                self.parse_pin(
                                    cfrom, cschem, clist, cinst, prefix, &pname, &mut sout,
                                );
                            }
                        }
                        b'v' => {
                            strt += 1;
                            if at(&t, strt) == b'"' {
                                is_quoted = true;
                                strt += 1;
                                i += 1;
                            }
                            if at(&t, strt) != b'"' && at(&t, strt) != 0 {
                                let mut f = strt + 1;
                                while at(&t, f) != 0 && !is_space(at(&t, f)) && at(&t, f) != b'"' {
                                    f += 1;
                                }
                                let vname = t.get(strt..f).unwrap_or(&[]).to_vec();
                                i += f - strt;
                                if is_quoted {
                                    i += 1;
                                }
                                self.parse_value(cschem, cinst, &vname, &mut sout);
                            }
                        }
                        c => {
                            if c == b'.'
                                && strncmp(t.get(strt + 1..).unwrap_or(&[]), b"ends", 4) == 0
                            {
                                self.n.spice_end = false;
                            }
                            // The C code overwrites the last character of the output.
                            if !sout.is_empty() {
                                if c == 0 {
                                    sout.pop();
                                } else if let Some(last) = sout.last_mut() {
                                    *last = c;
                                }
                            }
                        }
                    }
                } else {
                    if key.is_some() && self.call(clist).is_some_and(|c| c.devname.is_none()) {
                        let s = sout.clone();
                        if let Some(c) = self.callm(clist) {
                            c.devname = Some(s);
                        }
                    }
                    let c = at(&t, strt);
                    let rest = r.get(p..).unwrap_or(&[]);
                    if key.is_some() && textncomp(rest, b"?") {
                        if do_update || autonumber {
                            let newindex = if is_flat || cfrom.is_none() {
                                let dn = self
                                    .call(clist)
                                    .and_then(|c| c.devname.clone())
                                    .unwrap_or_default();
                                self.devflatindex(&dn)
                            } else {
                                self.devindex(cfrom, clist)
                            };
                            sout.extend_from_slice(d36a(newindex as i32 as i64).as_bytes());
                        }
                    } else {
                        if let Some(k) = key.clone() {
                            if self.call(clist).is_some_and(|c| c.devindex < 0) {
                                let ops = self.doc.obj(cschem).and_then(|o| o.param(&k)).cloned();
                                if let Some(OParam {
                                    value: ParamValue::String(ps),
                                    ..
                                }) = ops
                                {
                                    let pr = self.resolve(&ps, None);
                                    if textcomp(&pr, b"?") {
                                        if is_flat {
                                            let dn = self
                                                .call(clist)
                                                .and_then(|c| c.devname.clone())
                                                .unwrap_or_default();
                                            let ni = self.devflatindex(&dn);
                                            sout.extend_from_slice(
                                                d36a(ni as i32 as i64).as_bytes(),
                                            );
                                            i += 1;
                                            continue;
                                        } else if let Some(cf) = cfrom {
                                            let tail = t.get(strt..).unwrap_or(&[]);
                                            let (v, end) = strtol36(tail);
                                            if end < tail.len() {
                                                self.msg(format!(
                                                    "Warning:  Use of non-alphanumeric characters in component number \"{}\"",
                                                    String::from_utf8_lossy(tail)
                                                ));
                                            }
                                            let newindex = v as u32 as i32;
                                            if let Some(cc) = self.callm(clist) {
                                                cc.devindex = newindex;
                                            }
                                            let callobj = self.call(clist).map(|c| c.callobj);
                                            for pl in self.call_ids(cf) {
                                                let Some(pc) = self.call(pl) else { continue };
                                                if pl == clist || Some(pc.callobj) != callobj {
                                                    continue;
                                                }
                                                if pc.devindex == newindex
                                                    && self.samepart(pl, clist)
                                                {
                                                    let (so, st) = (
                                                        String::from_utf8_lossy(&sout).into_owned(),
                                                        String::from_utf8_lossy(tail).into_owned(),
                                                    );
                                                    self.msg(format!("Warning:  duplicate part number {so}{st} and {so}{st}"));
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if (is_symbol && c == b'm') || (is_iso && c == 0o265) {
                            sout.push(b'u');
                        } else {
                            sout.push(c);
                        }
                    }
                }
                i += 1;
            }
            if idx + 1 < ninfo {
                sout.push(b'\n');
            }
        }
        // C strings end at the first NUL.
        if let Some(z) = sout.iter().position(|&c| c == 0) {
            sout.truncate(z);
        }
        if sout.is_empty() {
            None
        } else {
            Some(sout)
        }
    }

    /// `%p` in an info label: the net connected to the named pin.
    fn parse_pin(
        &mut self,
        cfrom: Option<ObjId>,
        cschem: ObjId,
        clist: usize,
        cinst: InstRef,
        prefix: Option<&[u8]>,
        pname: &[u8],
        sout: &mut Vec<u8>,
    ) {
        let mut pschem = cschem;
        if self.ports(cschem).is_empty() {
            if let Some(s) = self.symschem(cschem) {
                if !self.ports(s).is_empty() {
                    pschem = s;
                }
            }
        }
        let mut portid = None;
        for port in self.ports(pschem) {
            let subnet = self.getsubnet(port.netid, pschem);
            let ppin = self.nettopin(port.netid, pschem, None);
            let ps = self.pinprint(ppin, None, subnet);
            if ps.as_slice() == pname {
                portid = Some(port.portid);
                break;
            }
        }
        match portid {
            Some(pid) => {
                let cport = self
                    .call(clist)
                    .and_then(|c| c.ports.iter().find(|p| p.portid == pid).copied());
                match (cport, cfrom) {
                    (Some(port), Some(cf)) => {
                        let ppin = self.nettopin(port.netid, cf, prefix);
                        let subnet = self.getsubnet(port.netid, cf);
                        let snew = self.pinprint(ppin, Some(cinst), subnet);
                        sout.extend_from_slice(&snew);
                    }
                    (Some(_), None) => {}
                    (None, _) => self.msg("Error: called non-existant port"),
                }
            }
            None => {
                let n = self.name(cschem);
                self.msg(format!(
                    "No pin named {} in device {n}",
                    String::from_utf8_lossy(pname)
                ));
            }
        }
    }

    /// `%v` in an info label (old-style parameter reference).
    fn parse_value(&mut self, cschem: ObjId, cinst: InstRef, vname: &[u8], sout: &mut Vec<u8>) {
        let key = String::from_utf8_lossy(vname).into_owned();
        if self
            .doc
            .obj(cschem)
            .is_some_and(|o| o.param(&key).is_some())
        {
            return;
        }
        let params = self
            .doc
            .obj(cschem)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        for ops in &params {
            let ParamValue::String(ps) = &ops.value else {
                continue;
            };
            let pr = self.resolve(ps, None);
            if !textcomp(&pr, vname) {
                continue;
            }
            let instops = self
                .inst(cinst)
                .and_then(|i| find_param(i, &params, &ops.key))
                .cloned();
            if let Some(OParam {
                value: ParamValue::String(optr),
                ..
            }) = instops
            {
                let r = self.resolve(&optr, Some(cinst));
                if !positions(&r).is_empty() {
                    sout.extend_from_slice(&textprint_resolved(&r));
                }
            }
            return;
        }
        let n = self.name(cschem);
        self.msg(format!("No parameter named {key} in device {n}"));
    }

    /// `%f` / `%F`: include a file verbatim.
    fn include_file(&mut self, fname: &[u8], include_once: bool, sout: &mut Vec<u8>) {
        let mut name = String::from_utf8_lossy(fname).into_owned();
        if let Some(rest) = name.strip_prefix('~') {
            if let Ok(h) = std::env::var("HOME") {
                name = format!("{h}{rest}");
            }
        }
        if let Some(var) = name.strip_prefix('$') {
            let end = var.find('/').unwrap_or(var.len());
            if let Ok(v) = std::env::var(var.get(..end).unwrap_or("")) {
                name = format!("{v}{}", var.get(end..).unwrap_or(""));
            }
        }
        let path = std::path::PathBuf::from(&name);
        let ident = file_identity(&path);
        if include_once {
            if let Some(id) = ident {
                if self.n.included.contains(&id) {
                    return;
                }
                self.n.included.push(id);
            } else {
                self.msg(format!("Error: Cannot stat include file \"{name}\""));
            }
        }
        const MAX_INCLUDE: u64 = 16 << 20;
        match std::fs::metadata(&path) {
            Ok(m) if m.len() <= MAX_INCLUDE => match std::fs::read(&path) {
                Ok(data) => {
                    for line in data.split_inclusive(|&c| c == b'\n') {
                        let z = line.iter().position(|&c| c == 0).unwrap_or(line.len());
                        sout.extend_from_slice(line.get(..z).unwrap_or(&[]));
                    }
                }
                Err(_) => self.msg(format!("No file named {name} found")),
            },
            _ => self.msg(format!("No file named {name} found")),
        }
    }

    // ----- index resolution ----------------------------------------------------------

    /// `resolve_devnames`
    pub fn resolve_devnames(&mut self, cschem: ObjId, depth: usize) {
        if depth > crate::connect::DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if !self.traversed(call.callobj) {
                self.set_traversed(call.callobj, true);
                self.resolve_devnames(call.callobj, depth + 1);
            }
            if self.call(c).is_some_and(|x| x.devname.is_none()) {
                let class = self.inst(call.callinst).and_then(|i| {
                    let op = self
                        .doc
                        .obj(i.thisobject)
                        .map(|o| o.params.as_slice())
                        .unwrap_or(&[]);
                    find_param(i, op, "class").cloned()
                });
                if let Some(OParam {
                    value: ParamValue::String(s),
                    ..
                }) = class
                {
                    let d = self.textprint(&s, None);
                    if let Some(x) = self.callm(c) {
                        x.devname = Some(d);
                    }
                } else if let Some(cthis) = self.inst_obj(call.callinst) {
                    let _ = self.parseinfo(Some(cschem), cthis, c, None, b"", false, true);
                }
            }
        }
    }

    /// `resolve_devindex`; with `autonumber`, instances with an "index" parameter of "?"
    /// and no instance value get the next free device index as instance value.
    pub fn resolve_devindex(&mut self, cschem: ObjId, autonumber: bool) {
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            let Some(tobj) = self.inst_obj(call.callinst) else {
                continue;
            };
            let found = ["index", "idx"].iter().find_map(|k| {
                self.doc
                    .obj(tobj)
                    .and_then(|o| o.param(k))
                    .map(|p| (k.to_string(), p.clone()))
            });
            match found {
                Some((
                    k,
                    OParam {
                        value: ParamValue::String(ps),
                        ..
                    },
                )) => {
                    let pr = self.resolve(&ps, None);
                    if !textcomp(&pr, b"?") {
                        continue;
                    }
                    let ips = self
                        .inst(call.callinst)
                        .and_then(|i| match_param(&i.params, &k))
                        .cloned();
                    if autonumber && ips.is_none() {
                        self.autonumber_call(cschem, c, call.callinst, tobj, &k);
                        continue;
                    }
                    if self.call(c).is_some_and(|x| x.devindex >= 0) {
                        continue;
                    }
                    match ips {
                        Some(ip) => {
                            let ParamValue::String(optr) = &ip.value else {
                                continue;
                            };
                            let text = match optr.first() {
                                Some(StringPart::Text(t)) => t.clone(),
                                _ => self.textprint(optr, None),
                            };
                            let (v, end) = strtol36(&text);
                            if end < text.len() {
                                if rxc_format_stringcomp(&ps, optr) {
                                    self.resolveparams(call.callinst);
                                } else {
                                    let dn = call
                                        .devname
                                        .clone()
                                        .map(|d| String::from_utf8_lossy(&d).into_owned());
                                    let on = self.name(call.callobj);
                                    self.msg(format!(
                                        "Warning:  Use of non-alphanumeric characters in component \"{}{}\" (instance of {on})",
                                        dn.unwrap_or_else(|| on.clone()),
                                        String::from_utf8_lossy(&text)
                                    ));
                                }
                            } else if let Some(x) = self.callm(c) {
                                x.devindex = v as u32 as i32;
                            }
                        }
                        None => {
                            self.devindex(Some(cschem), c);
                        }
                    }
                }
                Some(_) => {}
                None => {
                    let _ = self.parseinfo(Some(cschem), tobj, c, None, b"", autonumber, true);
                }
            }
        }
    }

    // Ported from xcircuit src/netlist.c (resolve_devindex), src/parameter.c (copyparams)
    /// The auto-numbering branch of `resolve_devindex`: `copyparams(cinst, cinst)`, then
    /// the instance value of parameter `key` becomes the next device index.
    fn autonumber_call(&mut self, cschem: ObjId, c: usize, cinst: InstRef, tobj: ObjId, key: &str) {
        let defaults = self
            .doc
            .obj(tobj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        if let Some(i) = self.inst_mut(cinst) {
            for cops in defaults {
                match i.params.iter().position(|p| p.key == cops.key) {
                    None => i.params.insert(0, cops),
                    Some(p) => {
                        let ip_expr = i
                            .params
                            .get(p)
                            .is_some_and(|x| matches!(x.value, ParamValue::Expr(_)));
                        if matches!(cops.value, ParamValue::Expr(_)) && !ip_expr {
                            i.params.remove(p);
                        }
                    }
                }
            }
        }
        let newindex = self.devindex(Some(cschem), c);
        let stmp = crate::state::d36a(i64::from(newindex)).into_bytes();
        if let Some(i) = self.inst_mut(cinst) {
            if let Some(ParamValue::String(v)) = i
                .params
                .iter_mut()
                .find(|p| p.key == key)
                .map(|p| &mut p.value)
            {
                match v.first_mut() {
                    Some(StringPart::Text(t)) => *t = stmp,
                    _ => v.insert(0, StringPart::Text(stmp)),
                }
            }
        }
    }

    /// `resolveparams` (instance values equal to the defaults are removed)
    fn resolveparams(&mut self, inst: InstRef) {
        let Some(obj) = self.inst_obj(inst) else {
            return;
        };
        if self.doc.is_page(obj).is_some() {
            return;
        }
        let defaults = self
            .doc
            .obj(obj)
            .map(|o| o.params.clone())
            .unwrap_or_default();
        if let Some(i) = self.inst_mut(inst) {
            i.params.retain(|ip| {
                !defaults
                    .iter()
                    .any(|op| op.key == ip.key && op.which == ip.which && op.value == ip.value)
            });
        }
    }

    /// `resolve_indices`
    pub fn resolve_indices(&mut self, cschem: ObjId, autonumber: bool, depth: usize) {
        if depth > crate::connect::DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            let Some(co) = self.call(c).map(|x| x.callobj) else {
                continue;
            };
            if !self.traversed(co) {
                self.set_traversed(co, true);
                self.resolve_indices(co, autonumber, depth + 1);
            }
        }
        self.resolve_devindex(cschem, autonumber);
    }

    /// `clear_indices`
    pub fn clear_indices(&mut self, cschem: ObjId, depth: usize) {
        if depth > crate::connect::DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            let Some(co) = self.call(c).map(|x| x.callobj) else {
                continue;
            };
            if !self.traversed(co) {
                self.set_traversed(co, true);
                self.clear_indices(co, depth + 1);
            }
            if let Some(x) = self.callm(c) {
                x.devindex = -1;
            }
        }
    }

    /// `opsubstitute(obj, inst)` with the instance's stored expression results written
    /// back.
    pub fn opsub(&mut self, obj: ObjId, inst: InstRef) {
        let Some(mut i) = self.inst(inst).cloned() else {
            return;
        };
        rxc_model::params::opsubstitute(self.doc, obj, Some(&mut i), self.ev);
        if let Some(t) = self.inst_mut(inst) {
            t.params = i.params;
        }
    }

    fn new_loccall(&mut self, cschem: ObjId, thisinst: InstRef) -> usize {
        self.n.calls.push(Call {
            cschem: None,
            callinst: thisinst,
            callobj: cschem,
            devname: None,
            devindex: -1,
            ports: Vec::new(),
        });
        self.n.calls.len() - 1
    }

    // ----- writers -------------------------------------------------------------------

    /// `writedevice`: 0 if the device wrote itself, -1 if not.
    fn writedevice(
        &mut self,
        out: &mut Vec<u8>,
        mode: &[u8],
        cfrom: ObjId,
        clist: usize,
        prefix: Option<&[u8]>,
    ) -> i32 {
        let Some(callobj) = self.call(clist).map(|c| c.callobj) else {
            out.extend_from_slice(b"error: null device\n");
            return -1;
        };
        let mut cthis = callobj;
        let st = self.schemtype(callobj);
        if st == PRIMARY || st == SECONDARY {
            if let Some(s) = self.symschem(callobj) {
                if starts(mode, b"flat") {
                    return -1;
                }
                cthis = s;
            }
        }
        match self.parseinfo(Some(cfrom), cthis, clist, prefix, mode, false, false) {
            Some(s) => {
                out.extend_from_slice(&s);
                out.push(b'\n');
                0
            }
            None => -1,
        }
    }

    /// `writeflat`
    pub fn writeflat(
        &mut self,
        cschem: ObjId,
        prefix: &[u8],
        out: &mut Vec<u8>,
        mode: &[u8],
        depth: usize,
    ) {
        if depth > crate::connect::DEPTH_LIMIT {
            return;
        }
        for c in self.call_ids(cschem) {
            if let Some(x) = self.callm(c) {
                x.devindex = -1;
            }
        }
        self.resolve_indices(cschem, false, depth);
        for c in self.call_ids(cschem) {
            self.makelocalpins(cschem, c, prefix);
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if self.writedevice(out, mode, cschem, c, Some(prefix)) < 0 {
                let idx = self.devindex(Some(cschem), c);
                let mut np = prefix.to_vec();
                np.extend_from_slice(format!("{}_{}/", self.name(call.callobj), idx).as_bytes());
                self.opsub(call.callobj, call.callinst);
                self.writeflat(call.callobj, &np, out, mode, depth + 1);
            }
            self.clearlocalpins(call.callobj);
        }
    }

    /// `topflat`
    pub fn topflat(
        &mut self,
        cschem: ObjId,
        thisinst: InstRef,
        prefix: &[u8],
        out: &mut Vec<u8>,
        mode: &[u8],
    ) {
        let loc = self.new_loccall(cschem, thisinst);
        let mut lm = mode.to_vec();
        lm.push(b'@');
        if let Some(s) = self.parseinfo(None, cschem, loc, None, &lm, false, false) {
            out.extend_from_slice(&s);
            out.push(b'\n');
        }
        self.writeflat(cschem, prefix, out, mode, 0);
        self.n.flatrecord.clear();
        if let Some(l) = lm.last_mut() {
            *l = b'-';
        }
        if let Some(s) = self.parseinfo(None, cschem, loc, None, &lm, false, false) {
            out.extend_from_slice(&s);
            out.push(b'\n');
        }
    }

    /// The port names of a subcircuit line, with SPICE continuation lines.
    fn write_port_names(
        &mut self,
        out: &mut Vec<u8>,
        cschem: ObjId,
        nets: &[i32],
        length: &mut usize,
    ) {
        for &netid in nets {
            let subnet = self.getsubnet(netid, cschem);
            let ppin = self.nettopin(netid, cschem, None);
            let ps = self.pinprint(ppin, None, subnet);
            let plen = ps.len() + 1;
            if *length + plen > 78 {
                out.extend_from_slice(b"\n+ ");
                *length = 0;
            } else {
                *length += plen;
            }
            out.push(b' ');
            out.extend_from_slice(&ps);
        }
    }

    /// `writesubcircuit`
    fn writesubcircuit(&mut self, out: &mut Vec<u8>, cschem: ObjId) {
        let ports = self.ports(cschem);
        if ports.is_empty() {
            return;
        }
        let name = self.name(cschem);
        out.extend_from_slice(format!(".subckt {name}").as_bytes());
        let mut length = 9 + name.len();
        let nets: Vec<i32> = ports.iter().map(|p| p.netid).collect();
        self.write_port_names(out, cschem, &nets, &mut length);
        out.push(b'\n');
    }

    /// `writehierarchy`
    pub fn writehierarchy(
        &mut self,
        cschem: ObjId,
        thisinst: InstRef,
        cfrom: Option<usize>,
        out: &mut Vec<u8>,
        mode: &[u8],
        depth: usize,
    ) {
        if self.traversed(cschem) || depth > crate::connect::DEPTH_LIMIT {
            return;
        }
        let loc = self.new_loccall(cschem, thisinst);
        let mut lm = mode.to_vec();
        lm.push(b'@');
        if let Some(s) = self.parseinfo(None, cschem, loc, None, &lm, false, false) {
            out.extend_from_slice(&s);
            out.push(b'\n');
        }
        let calls = self.call_ids(cschem);
        if !calls.is_empty() {
            for &c in &calls {
                let Some(call) = self.call(c).cloned() else {
                    continue;
                };
                if !self.traversed(call.callobj) {
                    if let Some(o) = self.inst_obj(call.callinst) {
                        self.opsub(o, call.callinst);
                    }
                    self.writehierarchy(call.callobj, call.callinst, Some(c), out, mode, depth + 1);
                    self.set_traversed(call.callobj, true);
                }
            }
            if self.schemtype(cschem) == FUNDAMENTAL {
                return;
            }
        }
        if self.has_calls(cschem) {
            match self.parseinfo(None, cschem, loc, None, mode, false, false) {
                Some(s) => {
                    if mode == b"spice" && find_sub(&s, b".subckt ").is_none() {
                        self.writesubcircuit(out, cschem);
                    }
                    out.extend_from_slice(&s);
                    out.push(b'\n');
                }
                None => self.writesubcircuit(out, cschem),
            }
        }
        self.resolve_devindex(cschem, false);
        for c in self.call_ids(cschem) {
            if self.writedevice(out, mode, cschem, c, None) >= 0 {
                continue;
            }
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            if self.schemtype(call.callobj) == TRIVIAL || !self.has_calls(call.callobj) {
                continue;
            }
            if let Some(x) = self.callm(c) {
                x.devname = Some(b"X".to_vec());
            }
            let idx = self.devindex(Some(cschem), c);
            out.extend_from_slice(format!("X{}", d36a(idx as i32 as i64)).as_bytes());
            let name = self.name(call.callobj);
            let mut length = 6;
            let nets: Vec<i32> = self
                .ports(call.callobj)
                .iter()
                .map(|p| match call.ports.iter().find(|q| q.portid == p.portid) {
                    Some(q) => q.netid,
                    None => i32::MIN,
                })
                .collect();
            for n in nets {
                // An unconnected port gets a new net number, computed when it is written.
                let n = if n == i32::MIN {
                    self.netmax(cschem) + 1
                } else {
                    n
                };
                self.write_port_names(out, cschem, &[n], &mut length);
            }
            if length + 1 + name.len() > 78 {
                out.extend_from_slice(b"\n+ ");
            }
            out.extend_from_slice(format!(" {name}\n").as_bytes());
        }
        if self.has_calls(cschem) {
            if let Some(l) = lm.last_mut() {
                *l = b'-';
            }
            match self.parseinfo(None, cschem, loc, None, &lm, false, false) {
                Some(s) => {
                    out.extend_from_slice(&s);
                    out.push(b'\n');
                    if cfrom.is_some() && mode == b"spice" && find_sub(&s, b".ends").is_none() {
                        out.extend_from_slice(b".ends\n");
                    }
                }
                None => {
                    if cfrom.is_some() {
                        out.extend_from_slice(b".ends\n");
                    }
                }
            }
            out.push(b'\n');
        }
    }

    /// `writepcb`
    pub fn writepcb(
        &mut self,
        pt: &mut PTable,
        cschem: ObjId,
        prefix: &[u8],
        mode: &[u8],
        depth: usize,
    ) -> bool {
        if depth > crate::connect::DEPTH_LIMIT {
            return false;
        }
        let mut outputdone = false;
        for p in self.poly_list(cschem) {
            let g = self.g(self.pg(p));
            for b in 0..g.subnets().max(1) {
                pt.add_net(cschem, g.netid_at(b));
            }
        }
        for l in self.label_list(cschem) {
            let g = self.g(self.lg(l));
            for b in 0..g.subnets().max(1) {
                pt.add_net(cschem, g.netid_at(b));
            }
        }
        self.resolve_devindex(cschem, false);
        let mut last_str: Vec<u8> = Vec::new();
        for c in self.call_ids(cschem) {
            let Some(call) = self.call(c).cloned() else {
                continue;
            };
            let cinst = call.callinst;
            if self.schemtype(call.callobj) == TRIVIAL {
                continue;
            }
            let mut cthis = call.callobj;
            let st = self.schemtype(call.callobj);
            if st == PRIMARY || st == SECONDARY {
                if let Some(s) = self.symschem(call.callobj) {
                    cthis = s;
                }
            }
            let sout = self.parseinfo(Some(cschem), cthis, c, Some(prefix), mode, false, true);
            match &sout {
                None => {
                    if self.call(c).is_some_and(|x| x.devname.is_none()) {
                        let n = self
                            .inst_obj(cinst)
                            .map(|o| self.name(o))
                            .unwrap_or_default();
                        if let Some(x) = self.callm(c) {
                            x.devname = Some(n.into_bytes());
                        }
                    }
                    let dn = self
                        .call(c)
                        .and_then(|x| x.devname.clone())
                        .unwrap_or_default();
                    let idx = self.devindex(Some(cschem), c);
                    last_str = dn;
                    last_str.push(b'_');
                    last_str.extend_from_slice(d36a(idx as i32 as i64).as_bytes());
                }
                Some(s) => {
                    let w: Vec<u8> = s
                        .iter()
                        .copied()
                        .skip_while(|&b| is_space(b))
                        .take_while(|&b| !is_space(b))
                        .collect();
                    if !w.is_empty() {
                        last_str = w;
                    }
                }
            }
            let mut newprefix = prefix.to_vec();
            newprefix.extend_from_slice(&last_str);
            newprefix.push(b'/');
            let dash = |np: &[u8]| -> Vec<u8> {
                let mut v = np.to_vec();
                if let Some(l) = v.last_mut() {
                    *l = b'-';
                }
                v
            };

            if let Some(s) = sout {
                let s = s.clone();
                let mut sptr = 0usize;
                while let Some(off) = s
                    .get(sptr..)
                    .and_then(|x| x.iter().position(|&b| b == b'='))
                {
                    let eq = sptr + off;
                    let mut lhs = eq as i64 - 1;
                    while lhs >= sptr as i64 && is_space(at(&s, lhs as usize)) {
                        lhs -= 1;
                    }
                    while lhs >= sptr as i64 && !is_space(at(&s, lhs as usize)) {
                        lhs -= 1;
                    }
                    let lhs = if lhs < sptr as i64 {
                        sptr
                    } else if is_space(at(&s, lhs as usize)) {
                        lhs as usize + 1
                    } else {
                        lhs as usize
                    };
                    let mut rhs = eq + 1;
                    while at(&s, rhs) != 0 && is_space(at(&s, rhs)) {
                        rhs += 1;
                    }
                    let mut rend = rhs;
                    while at(&s, rend) != 0 && !is_space(at(&s, rend)) {
                        rend += 1;
                    }
                    let lhs_s = s.get(lhs..eq).unwrap_or(&[]).to_vec();
                    let rhs_s = s.get(rhs..rend).unwrap_or(&[]).to_vec();

                    let implicit = match self.nametonet(cschem, Some(cinst), &rhs_s) {
                        Some(g) => g,
                        None => {
                            let gm = self.globalmax() - 1;
                            let nl = self.newg(GList::net(gm));
                            self.addglobalpin_text(cschem, Some(cinst), rhs_s.clone(), nl);
                            nl
                        }
                    };
                    let mut pinname = if newprefix.is_empty() {
                        Vec::new()
                    } else {
                        dash(&newprefix)
                    };
                    pinname.extend_from_slice(&lhs_s);
                    let iid = self.g(implicit).cid();
                    let (hidx, exists) = match pt.find(iid) {
                        Some(h) => {
                            let ex = pt.tabs.get(h).is_some_and(|t| t.pins.contains(&pinname));
                            (h, ex)
                        }
                        None => (pt.push(cschem, iid), false),
                    };
                    if !exists {
                        if let Some(t) = pt.tabs.get_mut(hidx) {
                            t.pins.insert(0, pinname);
                        }
                    }
                    sptr = rend;
                }
            }

            let mut outputcall = false;
            if self.has_calls(call.callobj) {
                for t in pt.tabs.iter_mut() {
                    if pushable(t) {
                        t.nets.insert(0, Vec::new());
                    }
                }
                for port in &call.ports {
                    let mut found = None;
                    for h in pt.order() {
                        let Some(t) = pt.tabs.get(h) else { continue };
                        if t.nets.is_empty() {
                            continue;
                        }
                        if let Some(next) = t.nets.get(1) {
                            if next.contains(&port.netid) {
                                found = Some(h);
                                break;
                            }
                        } else if port.netid < 0
                            && t.nets.first().and_then(|x| x.first()) == Some(&port.netid)
                        {
                            found = Some(h);
                            break;
                        }
                    }
                    if let Some(h) = found {
                        let locnet = self.translatedown(port.portid, call.callobj);
                        if let Some(head) = pt.tabs.get_mut(h).and_then(|t| t.nets.first_mut()) {
                            head.push(locnet);
                        }
                    }
                }
                outputcall = self.writepcb(pt, call.callobj, &newprefix, mode, depth + 1);
                for t in pt.tabs.iter_mut() {
                    if pushable(t) {
                        t.nets.remove(0);
                    }
                }
            }

            if !outputcall {
                for port in &call.ports {
                    let locnet = self.translatedown(port.portid, call.callobj);
                    if locnet < 0 {
                        continue;
                    }
                    let subnet = self.getsubnet(locnet, call.callobj);
                    let ppin = self.nettopin(locnet, call.callobj, None);
                    let mut found = None;
                    for h in pt.order() {
                        let Some(head) = pt.tabs.get(h).and_then(|t| t.nets.first()) else {
                            continue;
                        };
                        let Some(&first) = head.first() else { continue };
                        let hit = if first >= 0 {
                            head.contains(&port.netid)
                        } else {
                            first == port.netid
                        };
                        if hit {
                            found = Some(h);
                            break;
                        }
                    }
                    let snew = self.pinprint(ppin, Some(cinst), subnet);
                    match found {
                        None => {
                            let (a, b) = (
                                String::from_utf8_lossy(&newprefix),
                                String::from_utf8_lossy(&snew),
                            );
                            let m = format!("Warning:  Unconnected pin {a}{b}");
                            self.msg(m);
                        }
                        Some(h) => {
                            outputcall = true;
                            outputdone = true;
                            let mut s = if newprefix.is_empty() {
                                Vec::new()
                            } else {
                                dash(&newprefix)
                            };
                            s.extend_from_slice(&snew);
                            if let Some(t) = pt.tabs.get_mut(h) {
                                t.pins.insert(0, s);
                            }
                        }
                    }
                }
            }
            let _ = outputcall;
        }
        outputdone
    }

    /// `outputpcb`
    pub fn outputpcb(&mut self, pt: &PTable, out: &mut Vec<u8>) {
        let mut netidx = 1;
        for h in pt.order() {
            let Some(t) = pt.tabs.get(h) else { continue };
            if t.pins.is_empty() {
                continue;
            }
            let name = match t.nets.first().and_then(|x| x.first()) {
                Some(&n) => {
                    let subnet = self.getsubnet(n, t.cschem);
                    let ppin = self.nettopin(n, t.cschem, Some(b""));
                    self.pinprint(ppin, None, subnet)
                }
                None => {
                    let s = format!("NET{netidx} ").into_bytes();
                    netidx += 1;
                    s
                }
            };
            out.extend_from_slice(&name);
            for _ in name.len()..11 {
                out.push(b' ');
            }
            out.push(b' ');
            let mut ccol = 12;
            for pin in &t.pins {
                ccol += pin.len() + 3;
                if ccol > 78 {
                    out.extend_from_slice(b"\\\n              ");
                    ccol = 18 + pin.len();
                }
                out.extend_from_slice(&textprint_resolved(&[StringPart::Text(pin.clone())]));
                out.extend_from_slice(b"   ");
            }
            out.push(b'\n');
        }
    }
}

/// `stringcomp` (equal parts) for parameter strings.
fn rxc_format_stringcomp(a: &[StringPart], b: &[StringPart]) -> bool {
    a == b
}

/// File identity for include-once (inode on Unix).
#[cfg(unix)]
fn file_identity(p: &std::path::Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| m.ino())
}

#[cfg(not(unix))]
fn file_identity(p: &std::path::Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let c = std::fs::canonicalize(p).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    c.hash(&mut h);
    Some(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b36() {
        assert_eq!(convert_to_b36(1), 1);
        assert_eq!(convert_to_b36(10), 36);
        assert_eq!(convert_to_b36(12), 38);
        assert_eq!(strtol36(b"1R"), (36 + 27, 2));
        assert_eq!(strtol36(b"7?"), (7, 1));
        assert_eq!(strtol36(b"?"), (0, 0));
    }
}
