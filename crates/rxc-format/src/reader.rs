// SPDX-License-Identifier: MIT
//! Reader for XCircuit PostScript drawings (`.ps`) and libraries (`.lps`).
//!
//! Ported from xcircuit src/files.c (loadfile, loadlibrary, objectread, readlabel,
//! readparams, varpscan, varscan, varfscan, varpathscan, new_library_object,
//! library_object_unique, add_object_to_library, addtoinstlist, new_library_instance,
//! continueline, skiptocomment, cleanuplabel, addalias, cleanupaliases, objcompare,
//! AddNewTechnology), src/schema.c (checkschem, checksym, compare_qualified),
//! src/events.c (checkname, checkvalidname), src/functions.c (decomposearc).
//!
//! The parser follows the C code's character-pointer logic (lines are scanned from the
//! end for the keyword, values from the start), with bounds checks instead of undefined
//! behavior, and limits on file and line size.

use rxc_model::cfmt::*;
use rxc_model::params::ExprEval;
use rxc_model::*;
use std::path::{Path as FsPath, PathBuf};

/// Largest file accepted (XCircuit files are text; the biggest library is < 2 MB).
pub const MAX_FILE: usize = 64 << 20;
/// Largest logical (continued) line accepted.
pub const MAX_LINE: usize = 4 << 20;
/// Deepest object-definition nesting accepted.
pub const MAX_NESTING: usize = 64;

/// Load modes as the C code numbers them.
pub const FONTLIB: i32 = 0;
pub const LIBRARY: i32 = 3;

/// Where library, font and prolog files are searched (`XCIRCUIT_LIB_DIR` etc.).
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub lib_dirs: Vec<PathBuf>,
}

impl Env {
    /// Find a file as `libopen` does: the name as given, with `suffix` appended, in the
    /// current directory and then in each library directory.
    pub fn find(&self, name: &str, suffix: &str) -> Option<PathBuf> {
        let mut cands: Vec<PathBuf> = Vec::new();
        let p = PathBuf::from(name);
        let with_suffix = if name.ends_with(suffix) {
            None
        } else {
            Some(format!("{name}{suffix}"))
        };
        cands.push(p.clone());
        if let Some(s) = &with_suffix {
            cands.push(PathBuf::from(s));
        }
        if !p.is_absolute() {
            for d in &self.lib_dirs {
                cands.push(d.join(name));
                if let Some(s) = &with_suffix {
                    cands.push(d.join(s));
                }
            }
        }
        cands.into_iter().find(|c| c.is_file())
    }
}

/// Read a file with the size limit.
pub fn read_file(path: &FsPath) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() as usize > MAX_FILE {
        return Err(format!("{}: file too large", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Line source with C `fgets`/`getc` semantics.
struct Src {
    data: Vec<u8>,
    pos: usize,
}

impl Src {
    /// `fgets(buf, n, f)`: up to n-1 bytes, through the first '\n'. None at EOF.
    fn fgets(&mut self, n: usize) -> Option<Vec<u8>> {
        if self.pos >= self.data.len() {
            return None;
        }
        let max = n.saturating_sub(1).max(1);
        let rest = &self.data[self.pos..];
        let mut len = 0;
        while len < rest.len() && len < max {
            len += 1;
            if rest[len - 1] == b'\n' {
                break;
            }
        }
        let line = rest[..len].to_vec();
        self.pos += len;
        // C strings stop at NUL
        let l = c_len(&line);
        Some(line[..l].to_vec())
    }

    fn getc(&mut self) -> Option<u8> {
        let c = self.data.get(self.pos).copied();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn ungetc(&mut self) {
        self.pos = self.pos.saturating_sub(1);
    }

    /// `skiptocomment`
    fn skiptocomment(&mut self, temp: &mut Vec<u8>, length: usize) {
        let mut pch;
        loop {
            pch = self.getc();
            if pch != Some(b'\n') {
                break;
            }
        }
        if pch.is_some() {
            self.ungetc();
        }
        if pch == Some(b'%') {
            if let Some(l) = self.fgets(length) {
                *temp = l;
            }
        }
    }
}

fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// First word after skipping whitespace (`sscanf("%Ns")`), as a String.
fn word(b: &[u8], i: usize, max: usize) -> String {
    scan_word(b, i, max).map(|(w, _)| s(&w)).unwrap_or_default()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    find(hay, needle).is_some()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The reader state for one load operation.
pub struct Reader<'a> {
    pub doc: &'a mut Doc,
    pub env: &'a Env,
    pub eval: &'a mut dyn ExprEval,
    src: Src,
    /// `topobject` during this load (page object, or the library page object).
    top: ObjId,
    depth: usize,
}

/// Outcome of `objectread`: `true` = stopped at a page boundary/EOF, `false` = end of
/// object (`def`) or page (`showpage`).
type Stop = bool;

impl<'a> Reader<'a> {
    fn new(
        doc: &'a mut Doc,
        env: &'a Env,
        eval: &'a mut dyn ExprEval,
        data: Vec<u8>,
        top: ObjId,
    ) -> Self {
        Reader {
            doc,
            env,
            eval,
            src: Src { data, pos: 0 },
            top,
            depth: 0,
        }
    }

    fn version_lt(&self, v: &str) -> bool {
        compare_version(&self.doc.version, v) < 0
    }

    fn msg(&mut self, m: impl Into<String>) {
        self.doc.msg(m);
    }

    fn has_param(&self, o: ObjId, key: &str) -> bool {
        self.doc.obj(o).is_some_and(|x| x.param(key).is_some())
    }

    // ------------------------------------------------------------ value scanners

    /// `varpscan`: a short integer or a parameter reference (creating an eparam on `ep`).
    fn varpscan(
        &mut self,
        local: ObjId,
        line: &[u8],
        i: usize,
        value: &mut i16,
        ep: &mut Vec<EParam>,
        pointno: i32,
        offset: i32,
        which: u8,
    ) -> usize {
        match scan_short(line, i) {
            Some(r) => *value = r.value,
            None => {
                let key = s(&parse_ps_string(
                    line.get(i..).unwrap_or(&[]),
                    99,
                    false,
                    true,
                ));
                let mut epp = EParam::new(&key);
                epp.pdata = EParamData::Point(pointno);
                ep.insert(0, epp);
                let found = self
                    .doc
                    .obj_mut(local)
                    .and_then(|o| o.param_mut(&key))
                    .map(|ops| {
                        if let ParamValue::Float(f) = ops.value {
                            let iv = rxc_geom::to_int(f as f64 + if f < 0.0 { -0.1 } else { 0.1 });
                            ops.value = ParamValue::Int(iv);
                        }
                        ops.which = which;
                        match ops.value {
                            ParamValue::Int(iv) => iv as i16,
                            _ => 0,
                        }
                    });
                match found {
                    Some(v) => *value = v,
                    None => {
                        *value = 0;
                        self.msg(format!("Error:  parameter {key} was used but not defined!"));
                    }
                }
            }
        }
        *value = (*value as i32 - offset as i16 as i32) as i16;
        advance_token(line, skip_ws(line, i))
    }

    /// `varscan`
    fn varscan(
        &mut self,
        local: ObjId,
        line: &[u8],
        i: usize,
        value: &mut i16,
        ep: &mut Vec<EParam>,
        which: u8,
    ) -> usize {
        self.varpscan(local, line, i, value, ep, 0, 0, which)
    }

    /// `varscan` into an unsigned short field.
    fn varscan_u(
        &mut self,
        local: ObjId,
        line: &[u8],
        i: usize,
        value: &mut u16,
        ep: &mut Vec<EParam>,
        which: u8,
    ) -> usize {
        let mut v = *value as i16;
        let r = self.varscan(local, line, i, &mut v, ep, which);
        *value = v as u16;
        r
    }

    /// `varfscan`: a float or a parameter reference. `inst_style` gets `/sv` handling.
    fn varfscan(
        &mut self,
        local: ObjId,
        line: &[u8],
        i: usize,
        value: &mut f32,
        ep: &mut Vec<EParam>,
        which: u8,
        inst_style: Option<&mut u16>,
    ) -> usize {
        match scan_float(line, i) {
            Some(r) => *value = r.value,
            None => {
                let key = s(&parse_ps_string(
                    line.get(i..).unwrap_or(&[]),
                    99,
                    false,
                    true,
                ));
                if key.starts_with("/sv") {
                    if let Some(st) = inst_style {
                        *st &= !LINE_INVARIANT;
                        let next = advance_token(line, skip_ws(line, i));
                        return self.varfscan(local, line, next, value, ep, which, None);
                    }
                    // Non-instance: C casts any element to objinst; treat as a plain key.
                }
                ep.insert(0, EParam::new(&key));
                let found = self
                    .doc
                    .obj_mut(local)
                    .and_then(|o| o.param_mut(&key))
                    .map(|ops| {
                        ops.which = which;
                        match ops.value {
                            ParamValue::Float(f) => f,
                            ParamValue::Int(iv) => f32::from_bits(iv as u32),
                            _ => 0.0,
                        }
                    });
                match found {
                    Some(v) => *value = v,
                    None => self.msg(format!("Error: no parameter \"{key}\" defined!")),
                }
            }
        }
        advance_token(line, skip_ws(line, i))
    }

    /// `varpathscan`: like varpscan for path points; returns the next index and the new
    /// eparam (if a parameter was used), which is also prepended to the path's list.
    fn varpathscan(
        &mut self,
        local: ObjId,
        line: &[u8],
        i: usize,
        value: &mut i16,
        path_ep: &mut Vec<EParam>,
        elemidx: Option<usize>,
        nparts: usize,
        pointno: i32,
        offset: i32,
        which: u8,
    ) -> (usize, Option<EParam>) {
        let mut newep = None;
        match scan_short(line, i) {
            Some(r) => *value = r.value,
            None => {
                let key = s(&parse_ps_string(
                    line.get(i..).unwrap_or(&[]),
                    99,
                    false,
                    true,
                ));
                let pe0 = match elemidx {
                    None => Some(0i16),
                    Some(e) if e < nparts => Some(e as i16),
                    Some(_) => None,
                };
                match pe0 {
                    None => self.msg("Error:  Bad parameterized path point!"),
                    Some(pe0) => {
                        let mut epp = EParam::new(&key);
                        epp.pdata = EParamData::PathPt(pe0, pointno as i16);
                        newep = Some(epp.clone());
                        path_ep.insert(0, epp);
                        let found =
                            self.doc
                                .obj_mut(local)
                                .and_then(|o| o.param_mut(&key))
                                .map(|ops| {
                                    if let ParamValue::Float(f) = ops.value {
                                        let iv = rxc_geom::to_int(
                                            f as f64 + if f < 0.0 { -0.1 } else { 0.1 },
                                        );
                                        ops.value = ParamValue::Int(iv);
                                    }
                                    ops.which = which;
                                    match ops.value {
                                        ParamValue::Int(iv) => iv as i16,
                                        _ => 0,
                                    }
                                });
                        match found {
                            Some(v) => *value = v,
                            None => {
                                *value = 0;
                                self.msg(format!(
                                    "Error:  parameter {key} was used but not defined!"
                                ));
                            }
                        }
                    }
                }
            }
        }
        *value = (*value as i32 - offset as i16 as i32) as i16;
        (advance_token(line, skip_ws(line, i)), newep)
    }

    // ------------------------------------------------------------ labels

    /// `readlabel`: parse label segments from `src` (up to its end) into `out`.
    fn readlabel(&mut self, local: ObjId, src: &[u8], out: &mut Vec<StringPart>) {
        let mut fline = false;
        let mut buf = src.to_vec();
        let mut seg = 0usize;
        // makesegment(strhead, *strhead) inserts at the head: parts are built in reverse.
        let mut rev: Vec<StringPart> = Vec::new();
        loop {
            if at(&buf, seg) == 0 {
                break;
            }
            while is_space(at(&buf, seg)) && at(&buf, seg) != 0 {
                seg += 1;
            }
            let c = at(&buf, seg);
            let mut endptr;
            if c == b'(' || c == b'{' {
                endptr = find_delimiter(&buf, seg);
                if endptr < buf.len() {
                    buf[endptr] = 0;
                }
                endptr += 1;
                if c == b'(' && at(&buf, seg + 1) == 0 {
                    seg = endptr;
                    continue;
                }
            } else if c == 0 || c == b'}' {
                break;
            } else {
                endptr = seg; // set below
            }

            let mut part: Option<StringPart>;
            if c == b'{' {
                // command name: last token before the closing brace
                let mut cmd = endptr.saturating_sub(2);
                while cmd > seg && is_space(at(&buf, cmd)) {
                    cmd -= 1;
                }
                while cmd > seg && !is_space(at(&buf, cmd)) {
                    cmd -= 1;
                }
                if is_space(at(&buf, cmd)) || cmd == seg {
                    cmd += 1;
                }
                // C: cmdptr++ after the loop always; when it stopped at seg ('{'), cmd = seg+1
                let segb = seg + 1;
                let cmds = &buf[cmd.min(buf.len())..c_len_from(&buf, cmd)];
                let eq = |k: &[u8]| cmds == k;
                let pre = |k: &[u8]| cmds.starts_with(k);
                if pre(b"Ss") {
                    part = Some(StringPart::Superscript);
                } else if pre(b"ss") {
                    part = Some(StringPart::Subscript);
                } else if pre(b"ns") {
                    part = Some(StringPart::NormalScript);
                } else if pre(b"hS") {
                    part = Some(StringPart::HalfSpace);
                } else if pre(b"qS") {
                    part = Some(StringPart::QtrSpace);
                } else if pre(b"CR") {
                    part = Some(StringPart::Return(0));
                } else if eq(b"Ts") {
                    part = Some(StringPart::TabStop);
                } else if eq(b"Tf") {
                    part = Some(StringPart::TabForward);
                } else if eq(b"Tb") {
                    part = Some(StringPart::TabBackward);
                } else if pre(b"ol") {
                    part = Some(StringPart::Overline);
                    fline = true;
                } else if pre(b"ul") {
                    part = Some(StringPart::Underline);
                    fline = true;
                } else if pre(b"sce") {
                    part = Some(StringPart::Color(DEFAULTCOLOR));
                } else if cmd == segb {
                    part = Some(StringPart::NoLine);
                    fline = false;
                } else if eq(b"bs") {
                    self.msg("Warning:  Obsolete backspace command ommitted in text");
                    // C leaves the new segment with an uninitialized type; use NOLINE.
                    part = Some(StringPart::NoLine);
                } else if eq(b"Kn") {
                    let kx = scan_int(&buf, segb).map(|r| r.value).unwrap_or(0);
                    let ky = scan_int(&buf, segb)
                        .and_then(|r| scan_int(&buf, r.end))
                        .map(|r| r.value)
                        .unwrap_or(0);
                    part = Some(StringPart::Kern(kx as i16, ky as i16));
                } else if eq(b"MR") {
                    let w = scan_int(&buf, segb).map(|r| r.value).unwrap_or(0);
                    part = Some(StringPart::MarginStop(w));
                } else if eq(b"scb") {
                    let r = scan_float(&buf, segb);
                    let g = r.and_then(|r| scan_float(&buf, r.end));
                    let b = g.and_then(|g| scan_float(&buf, g.end));
                    let (cr, cg, cb) = (
                        r.map(|x| x.value).unwrap_or(0.0),
                        g.map(|x| x.value).unwrap_or(0.0),
                        b.map(|x| x.value).unwrap_or(0.0),
                    );
                    let idx = self.doc.alloc_color(
                        rxc_geom::to_int(cr as f64 * 65535.0),
                        rxc_geom::to_int(cg as f64 * 65535.0),
                        rxc_geom::to_int(cb as f64 * 65535.0),
                    );
                    part = Some(StringPart::Color(idx));
                } else if eq(b"cf") {
                    // font name after '/', then optional scale
                    let mut np = segb;
                    while at(&buf, np) != b'/' && at(&buf, np) != 0 {
                        np += 1;
                    }
                    if at(&buf, np) == 0 {
                        self.msg("Error:  Bad change-font command");
                        part = Some(StringPart::NoLine);
                    } else {
                        np += 1;
                        let mut nx = np;
                        while nx < buf.len() && !is_space(buf[nx]) && buf[nx] != 0 {
                            nx += 1;
                        }
                        let fname = s(&buf[np..nx]);
                        let mut next = nx + 1;
                        while is_space(at(&buf, next)) {
                            next += 1;
                        }
                        let mut j = self.doc.font_index(&fname).map(|x| x as i32);
                        if j.is_none() {
                            if crate::fonts::loadfontfile(self.doc, self.env, &fname) < 0 {
                                if !self.doc.fonts.is_empty() {
                                    self.msg(format!(
                                        "Error:  Font \"{fname}\" not found---using default."
                                    ));
                                    j = Some(0);
                                } else {
                                    self.msg("Error:  No fonts!");
                                }
                            } else {
                                j = self.doc.font_index(&fname).map(|x| x as i32);
                            }
                        }
                        let j = j.unwrap_or(self.doc.fonts.len() as i32);
                        if at(&buf, next).is_ascii_digit() {
                            let sc = scan_float(&buf, next).map(|r| r.value).unwrap_or(1.0);
                            rev.push(StringPart::Scale(sc));
                        }
                        part = Some(StringPart::Font(j));
                    }
                } else {
                    self.msg("Error:  unknown substring function");
                    part = Some(StringPart::NoLine);
                }
            } else if c == b'(' {
                if fline {
                    rev.push(StringPart::NoLine);
                    fline = false;
                }
                let body_start = seg + 1;
                let body_end = c_len_from(&buf, body_start);
                let body = parse_ps_string(
                    &buf[body_start.min(buf.len())..body_end],
                    body_end - body_start,
                    true,
                    true,
                );
                part = Some(StringPart::Text(body));
            } else {
                // parameter key
                let key = s(&parse_ps_string(
                    &buf[seg.min(buf.len())..],
                    99,
                    false,
                    true,
                ));
                part = None;
                if !key.is_empty() {
                    if self.has_param(local, &key) {
                        part = Some(StringPart::ParamStart(key));
                    } else {
                        self.msg(format!("readlabel() error:  No such parameter {key}!"));
                    }
                } else {
                    // C: an empty key still leaves the new (uninitialized) segment; drop it.
                }
                endptr = seg + 1;
                while at(&buf, endptr) != 0 && !is_space(at(&buf, endptr)) {
                    endptr += 1;
                }
            }
            if let Some(p) = part {
                rev.push(p);
            }
            seg = endptr;
            if rev.len() > 1 << 20 {
                break;
            }
        }
        // rev holds parts in creation order; each makesegment inserted at the head of
        // the string, so the final order is the reverse (labels are written reversed).
        rev.reverse();
        let mut combined = rev;
        combined.append(out);
        *out = combined;
    }

    /// `cleanuplabel`. A deleted part is removed with `deletestring` semantics: the
    /// neighbours merge if both are text, and deleting the first part ends the cleanup.
    fn cleanuplabel(&self, parts: &mut Vec<StringPart>) {
        let mut oldfont = -1i32;
        let mut curfont = -1i32;
        let mut fline = false;
        let old = self.version_lt("2.3");
        let mut i = 0;
        while i < parts.len() {
            let mut delete = false;
            match parts[i] {
                StringPart::Font(f) => {
                    if curfont == f {
                        if fline {
                            parts[i] = StringPart::NoLine;
                        } else {
                            delete = true;
                        }
                    } else {
                        curfont = f;
                    }
                }
                StringPart::Scale(_) => delete = old,
                StringPart::ParamEnd => {
                    curfont = -1;
                    oldfont = -1;
                }
                StringPart::Overline | StringPart::Underline => fline = true,
                StringPart::NoLine => fline = false,
                StringPart::NormalScript | StringPart::Return(_) => {
                    if oldfont != -1 {
                        curfont = oldfont;
                        oldfont = -1;
                    }
                }
                StringPart::Subscript | StringPart::Superscript => {
                    if oldfont == -1 {
                        oldfont = curfont;
                    }
                }
                _ => {}
            }
            if delete {
                delete_part(parts, i);
                if i == 0 {
                    break;
                }
                // continue with the part after the previous one
                continue;
            }
            i += 1;
        }
    }

    // ------------------------------------------------------------ parameters

    /// `readparams`: parameters of an instance (`inst` = Some) or an object's defaults.
    fn readparams(
        &mut self,
        local: Option<ObjId>,
        mut inst: Option<&mut Instance>,
        ipassed: &mut Vec<EParam>,
        libobj: ObjId,
        buffer: &[u8],
    ) {
        let mut buf = buffer.to_vec();
        let arr = match find(&buf, b"<<") {
            Some(p) => p,
            None => match buf.iter().position(|&c| c == b'[') {
                Some(p) => p,
                None => return,
            },
        };
        let mut arrayptr = arr;
        let mut endptr = find_delimiter(&buf, arrayptr);
        if at(&buf, arrayptr) == b'<' {
            arrayptr += 1;
            endptr = endptr.saturating_sub(1);
        }
        arrayptr += 1;
        while is_space(at(&buf, arrayptr)) && at(&buf, arrayptr) != 0 {
            arrayptr += 1;
        }
        let is_dict = at(&buf, endptr) == b'>';
        let mut paramno = 0;
        let libname = self.doc.name(libobj).to_string();
        let mut guard = 0;
        while at(&buf, arrayptr) != 0 && arrayptr < endptr {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            let key: String;
            if is_dict {
                if at(&buf, arrayptr) != b'/' {
                    self.msg("Error: Dictionary key is a literal, not a name");
                } else {
                    arrayptr += 1;
                }
                key = s(&parse_ps_string(
                    &buf[arrayptr.min(buf.len())..],
                    99,
                    false,
                    true,
                ));
                arrayptr = advance_token(&buf, arrayptr);
            } else {
                paramno += 1;
                key = format!("v{paramno}");
            }

            let objops: Option<OParam> = if inst.is_some() {
                match self.doc.obj(libobj).and_then(|o| o.param(&key)).cloned() {
                    Some(o) => Some(o),
                    None => {
                        self.msg(format!(
                            "Error: parameter {key} does not exist in object {libname}!"
                        ));
                        return;
                    }
                }
            } else {
                None
            };

            // The new parameter (value filled below).
            let mut newops = OParam {
                key: key.clone(),
                which: objops.as_ref().map(|o| o.which).unwrap_or(0),
                value: ParamValue::Float(0.0),
            };
            let mut keep = true;

            let c = at(&buf, arrayptr);
            let mut arraynext = if c == b'(' || c == b'{' {
                find_delimiter(&buf, arrayptr)
            } else {
                arrayptr
            };
            arraynext = advance_token(&buf, arraynext);

            if is_dict && arraynext < endptr && at(&buf, arraynext) != b'/' {
                // expression: (result) (expr) pop
                let mut expr_src: Option<(usize, usize)> = None;
                let cn = at(&buf, arraynext);
                if cn == b'(' || cn == b'{' {
                    let substrend = find_delimiter(&buf, arraynext);
                    let arraysave = arraynext + 1;
                    arraynext = advance_token(&buf, substrend);
                    expr_src = Some((arraysave, substrend));
                    newops.which = P_EXPRESSION;
                }
                if !buf.get(arraynext..).is_some_and(|t| t.starts_with(b"pop ")) {
                    self.msg("Error:  bad expression parameter!");
                    newops.value = ParamValue::Expr("expr 0".into());
                    arrayptr = advance_token(&buf, arrayptr);
                } else {
                    let (a, b) = expr_src.unwrap_or((arraynext, arraynext));
                    newops.value = ParamValue::Expr(s(buf.get(a..b).unwrap_or(&[])));
                    arrayptr = advance_token(&buf, arraynext);
                }
            } else if c == b'(' || c == b'{' {
                let substrend = find_delimiter(&buf, arrayptr) + 1;
                let mut body_start = arrayptr;
                if c == b'{' {
                    body_start += 1;
                }
                let body: Vec<u8> = buf
                    .get(body_start..substrend.min(buf.len()))
                    .unwrap_or(&[])
                    .to_vec();
                let r = scan_float(&body, 0);
                let g = r.and_then(|r| scan_float(&body, r.end));
                let b = g.and_then(|g| scan_float(&body, g.end));
                if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                    newops.which = P_COLOR;
                    let idx = self.doc.alloc_color(
                        rxc_geom::to_int(r.value as f64 * 65535.0),
                        rxc_geom::to_int(g.value as f64 * 65535.0),
                        rxc_geom::to_int(b.value as f64 * 65535.0),
                    );
                    newops.value = ParamValue::Int(idx);
                } else {
                    newops.which = P_SUBSTRING;
                    let mut src_text = body.clone();
                    if key == "link" {
                        let ln = libname.as_bytes();
                        if src_text.len() == ln.len() + 2
                            && src_text.get(1..1 + ln.len()) == Some(ln)
                            && src_text.last() == Some(&b')')
                        {
                            src_text = b"(%n)".to_vec();
                        }
                    }
                    let mut st = Vec::new();
                    self.readlabel(libobj, &src_text, &mut st);
                    st.push(StringPart::ParamEnd);
                    newops.value = ParamValue::String(st);
                }
                arrayptr = substrend;
                while is_space(at(&buf, arrayptr)) && at(&buf, arrayptr) != 0 {
                    arrayptr += 1;
                }
            } else {
                let ty = objops
                    .as_ref()
                    .map(|o| o.value.type_code())
                    .unwrap_or(XC_FLOAT);
                let mut scanned = false;
                match ty {
                    XC_FLOAT => {
                        if let Some(r) = scan_float(&buf, arrayptr) {
                            newops.value = ParamValue::Float(r.value);
                            scanned = true;
                        }
                    }
                    XC_INT => {
                        newops.value = ParamValue::Int(0);
                        if let Some(r) = scan_int(&buf, arrayptr) {
                            newops.value = ParamValue::Int(r.value);
                            scanned = true;
                        }
                    }
                    XC_EXPR => {
                        // instance results of expressions are regenerated: drop it
                        keep = false;
                        scanned = true;
                    }
                    _ => {
                        // XC_STRING: placeholder, replaced by opsubstitute
                        newops.value = ParamValue::String(vec![
                            StringPart::Text(Vec::new()),
                            StringPart::ParamEnd,
                        ]);
                    }
                }
                if !scanned {
                    let pkey = s(&parse_ps_string(
                        &buf[arrayptr.min(buf.len())..],
                        99,
                        false,
                        true,
                    ));
                    match (inst.is_some(), local) {
                        (true, Some(l)) => {
                            if !self.has_param(l, &pkey) {
                                self.msg(format!(
                                    "Error: parameter value {pkey} cannot be parsed!"
                                ));
                                if let ParamValue::String(st) = &mut newops.value {
                                    if let Some(StringPart::Text(t)) = st.first_mut() {
                                        *t = pkey.as_bytes().to_vec();
                                    }
                                }
                            } else {
                                let mut epp = EParam::new(&pkey);
                                epp.flags |= P_INDIRECT;
                                epp.pdata = EParamData::RefKey(key.clone());
                                ipassed.insert(0, epp);
                            }
                        }
                        _ => self.msg(format!("Error: parameter default {pkey} cannot be parsed!")),
                    }
                }
                arrayptr = advance_token(&buf, arrayptr);
            }

            if keep {
                match inst.as_deref_mut() {
                    Some(i) => {
                        // delete duplicates, then append
                        i.params.retain(|p| p.key != newops.key);
                        i.params.push(newops);
                    }
                    None => {
                        if let Some(o) = self.doc.obj_mut(libobj) {
                            o.params.push(newops);
                        }
                    }
                }
            }
            let _ = &mut buf;
        }

        // opsubstitute + calcbboxinst for instances with parameters
        if let Some(i) = inst {
            if !i.params.is_empty() {
                rxc_model::params::opsubstitute(self.doc, libobj, Some(i), self.eval);
                rxc_text::bbox::calcbboxinst(self.doc, i, self.eval);
            }
        }
    }
}

/// `deletestring` (with merge) on a part list.
pub(crate) fn delete_part(parts: &mut Vec<StringPart>, i: usize) {
    if i >= parts.len() {
        return;
    }
    parts.remove(i);
    if i > 0 && i < parts.len() {
        if let (StringPart::Text(_), StringPart::Text(_)) = (&parts[i - 1], &parts[i]) {
            if let StringPart::Text(b) = parts.remove(i) {
                if let Some(StringPart::Text(a)) = parts.get_mut(i - 1) {
                    a.extend_from_slice(&b);
                }
            }
        }
    }
}

fn c_len_from(buf: &[u8], i: usize) -> usize {
    let mut j = i.min(buf.len());
    while j < buf.len() && buf[j] != 0 {
        j += 1;
    }
    j
}

/// Scan backwards over spaces then over a token (`for (--k; *k == ' '; k--); for (; *k != ' '; k--);`).
fn back_token(buf: &[u8], mut k: usize) -> usize {
    k = k.saturating_sub(1);
    while k > 0 && at(buf, k) == b' ' {
        k -= 1;
    }
    while k > 0 && at(buf, k) != b' ' {
        k -= 1;
    }
    k
}

impl<'a> Reader<'a> {
    /// Parse the "addtox"/"addtoy" offsets before a keyword; returns (px, py).
    fn addto(
        &mut self,
        local: ObjId,
        buf: &[u8],
        keyptr: usize,
        ep: &mut Vec<EParam>,
        offx: i32,
        offy: i32,
    ) -> (i16, i16, usize) {
        let (mut px, mut py) = (0i16, 0i16);
        let mut k = back_token(buf, keyptr);
        let mut guard = 0;
        while buf.get(k + 1..).is_some_and(|t| t.starts_with(b"addto")) && guard < 8 {
            guard += 1;
            let save = k + 1;
            k = back_token(buf, k);
            if at(buf, save + 5) == b'x' {
                self.varpscan(local, buf, k + 1, &mut px, ep, -1, offx, P_POSITION_X);
            } else {
                self.varpscan(local, buf, k + 1, &mut py, ep, -1, offy, P_POSITION_Y);
            }
            k = back_token(buf, k);
        }
        (px, py, k)
    }

    /// `objectread`: read elements into `local` until `showpage`, `def`, a page boundary
    /// or the end of the file.
    #[allow(clippy::cognitive_complexity)]
    fn objectread(
        &mut self,
        local: ObjId,
        offx: i16,
        offy: i16,
        mode: i32,
        retstr: &mut Vec<u8>,
        ccolor: i32,
        deftech: Option<&str>,
    ) -> Stop {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            self.depth -= 1;
            self.msg("Error: object definitions nested too deeply.");
            retstr.clear();
            return true;
        }
        let r = self.objectread_inner(
            local,
            offx as i32,
            offy as i32,
            mode,
            retstr,
            ccolor,
            deftech,
        );
        self.depth -= 1;
        r
    }

    fn objectread_inner(
        &mut self,
        local: ObjId,
        offx: i32,
        offy: i32,
        mode: i32,
        retstr: &mut Vec<u8>,
        ccolor: i32,
        deftech: Option<&str>,
    ) -> Stop {
        let mut curcolor = ccolor;
        let mut colorkey: Option<String> = None;
        let mut keyword = String::new();
        let mut tmpfont: i32 = -1;
        let mut tmpscale: f32 = 0.0;
        let mut buffer: Vec<u8> = Vec::new();
        let mut temp = 0usize;
        // path state
        let mut cur_path: Option<(Element, Path)> = None;
        let mut startpoint = Point::default();
        let mut epptrx: Option<EParam> = None;
        let mut epptry: Option<EParam> = None;

        loop {
            let Some(chunk) = self.src.fgets(255) else {
                if keyword != "restore" {
                    self.msg("Error: end of file.");
                    retstr.clear();
                }
                break;
            };
            buffer.truncate(temp);
            buffer.extend_from_slice(&chunk);
            temp = 0;
            if buffer.len() > MAX_LINE {
                self.msg("Error: line too long.");
                retstr.clear();
                return true;
            }
            let mut lineptr = buffer
                .iter()
                .position(|&c| c == b'\n')
                .unwrap_or(buffer.len());
            if lineptr > 0 && at(&buffer, lineptr - 1) == b'\r' {
                lineptr -= 1;
            }
            if lineptr == 0 {
                continue;
            }
            let mut keyptr = lineptr - 1;
            while keyptr > 0 && is_space(at(&buffer, keyptr)) {
                keyptr -= 1;
            }
            while keyptr > 0 && !is_space(at(&buffer, keyptr)) {
                keyptr -= 1;
            }
            keyword = word(&buffer, keyptr, 79);
            let kw = keyword.as_str();
            let buf = buffer.clone();

            match kw {
                "showpage" => {
                    *retstr = buf.iter().take(149).copied().collect();
                    self.check_symbol_pins(local);
                    return false;
                }
                "scb" => {
                    let r = scan_float(&buf, 0);
                    let g = r.and_then(|r| scan_float(&buf, r.end));
                    let b = g.and_then(|g| scan_float(&buf, g.end));
                    if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                        curcolor = self.doc.alloc_color(
                            rxc_geom::to_int(r.value as f64 * 65535.0),
                            rxc_geom::to_int(g.value as f64 * 65535.0),
                            rxc_geom::to_int(b.value as f64 * 65535.0),
                        );
                        colorkey = None;
                    } else {
                        let k = s(&parse_ps_string(&buf, 29, false, true));
                        let k = k.trim_start().to_string();
                        let tmpkey = s(&parse_ps_string(k.as_bytes(), 29, false, true));
                        if let Some(ops) =
                            self.doc.obj_mut(local).and_then(|o| o.param_mut(&tmpkey))
                        {
                            if ops.which == P_EXPRESSION {
                                ops.which = P_COLOR;
                            }
                            if ops.which == P_COLOR {
                                colorkey = Some(ops.key.clone());
                                curcolor = match ops.value {
                                    ParamValue::Int(i) => i,
                                    _ => DEFAULTCOLOR,
                                };
                            }
                        }
                    }
                }
                "sce" => {
                    curcolor = ccolor;
                    colorkey = None;
                }
                "beginpath" => {
                    let mut pe = Element::new(
                        curcolor,
                        Kind::Polygon(Polygon {
                            style: 0,
                            width: 1.0,
                            points: vec![],
                        }),
                    );
                    let mut path = Path {
                        style: 0,
                        width: 1.0,
                        parts: Vec::new(),
                    };
                    let mut ep = Vec::new();
                    // addtox / addtoy before "beginpath"
                    let (mut px, mut py) = (0i16, 0i16);
                    let mut k = back_token(&buf, keyptr);
                    let mut guard = 0;
                    while buf.get(k + 1..).is_some_and(|t| t.starts_with(b"addto")) && guard < 8 {
                        guard += 1;
                        let save = k + 1;
                        k = back_token(&buf, k);
                        if at(&buf, save + 5) == b'x' {
                            self.varpscan(
                                local,
                                &buf,
                                k + 1,
                                &mut px,
                                &mut ep,
                                -1,
                                offx,
                                P_POSITION_X,
                            );
                        } else {
                            self.varpscan(
                                local,
                                &buf,
                                k + 1,
                                &mut py,
                                &mut ep,
                                -1,
                                offy,
                                P_POSITION_Y,
                            );
                        }
                        k = back_token(&buf, k);
                    }
                    let mut sx = 0i16;
                    let mut sy = 0i16;
                    let (i1, ex) = self.varpathscan(
                        local,
                        &buf,
                        0,
                        &mut sx,
                        &mut ep,
                        None,
                        0,
                        0,
                        offx + px as i32,
                        P_POSITION_X,
                    );
                    let (_i2, ey) = self.varpathscan(
                        local,
                        &buf,
                        i1,
                        &mut sy,
                        &mut ep,
                        None,
                        0,
                        0,
                        offy + py as i32,
                        P_POSITION_Y,
                    );
                    startpoint = Point::new(sx, sy);
                    epptrx = ex;
                    epptry = ey;
                    if let Some(ck) = &colorkey {
                        ep.insert(0, EParam::new(ck));
                    }
                    pe.passed = ep;
                    cur_path = Some((pe, path.clone()));
                    let _ = &mut path;
                }
                "endpath" => {
                    if let Some((mut pe, mut path)) = cur_path.take() {
                        let mut st = path.style as i16;
                        let i1 = self.varscan(local, &buf, 0, &mut st, &mut pe.passed, P_STYLE);
                        path.style = st as u16;
                        let mut w = path.width;
                        self.varfscan(local, &buf, i1, &mut w, &mut pe.passed, P_LINEWIDTH, None);
                        path.width = w;
                        if !path.parts.is_empty() {
                            pe.kind = Kind::Path(path);
                            self.push_part(local, pe);
                        }
                    }
                }
                "polyc" => {
                    let Some((mut pe, mut path)) = cur_path.take() else {
                        continue;
                    };
                    let mut ep2 = Vec::new();
                    let (px, py, k) = self.addto(local, &buf, keyptr, &mut ep2, offx, offy);
                    let tmpnum = scan_short(&buf, k).map(|r| r.value).unwrap_or(0);
                    let number = (tmpnum as i32 + 1).clamp(1, 1 << 16) as usize;
                    // pre-parameterized first point
                    let partidx = path.parts.len(); // index the new polygon will get
                    for e in [&epptrx, &epptry].into_iter().flatten() {
                        let mut n = e.clone();
                        // C: pathpt[0] = parts - 1 after NEW_POLY incremented parts
                        n.pdata = EParamData::PathPt(partidx as i16, 0);
                        pe.passed.insert(0, n);
                    }
                    let mut points = vec![Point::default(); number];
                    let nparts = partidx + 1;
                    let mut li = 0usize;
                    let last = number - 1;
                    let mut vx = 0i16;
                    let mut vy = 0i16;
                    let (n1, ex) = self.varpathscan(
                        local,
                        &buf,
                        li,
                        &mut vx,
                        &mut pe.passed,
                        Some(partidx),
                        nparts,
                        last as i32,
                        offx + px as i32,
                        P_POSITION_X,
                    );
                    let (n2, ey) = self.varpathscan(
                        local,
                        &buf,
                        n1,
                        &mut vy,
                        &mut pe.passed,
                        Some(partidx),
                        nparts,
                        last as i32,
                        offy + py as i32,
                        P_POSITION_Y,
                    );
                    li = n2;
                    epptrx = ex;
                    epptry = ey;
                    if let Some(p) = points.get_mut(last) {
                        *p = Point::new(vx, vy);
                    }
                    let mut idx = last;
                    while idx > 1 {
                        idx -= 1;
                        let (a, _) = self.varpathscan(
                            local,
                            &buf,
                            li,
                            &mut vx,
                            &mut pe.passed,
                            Some(partidx),
                            nparts,
                            idx as i32,
                            offx + px as i32,
                            P_POSITION_X,
                        );
                        let (b, _) = self.varpathscan(
                            local,
                            &buf,
                            a,
                            &mut vy,
                            &mut pe.passed,
                            Some(partidx),
                            nparts,
                            idx as i32,
                            offy + py as i32,
                            P_POSITION_Y,
                        );
                        li = b;
                        if let Some(p) = points.get_mut(idx) {
                            *p = Point::new(vx, vy);
                        }
                    }
                    if let Some(p) = points.first_mut() {
                        *p = startpoint;
                    }
                    if let Some(p) = points.last() {
                        startpoint = *p;
                    }
                    let mut poly = Element::new(
                        curcolor,
                        Kind::Polygon(Polygon {
                            style: UNCLOSED,
                            width: 1.0,
                            points,
                        }),
                    );
                    poly.passed = ep2;
                    path.parts.push(poly);
                    cur_path = Some((pe, path));
                }
                "arc" | "arcn" | "pellip" | "nellip" => {
                    let Some((pe, mut path)) = cur_path.take() else {
                        continue;
                    };
                    let mut ep = Vec::new();
                    let mut a = Arc {
                        style: UNCLOSED,
                        width: 1.0,
                        radius: 0,
                        yaxis: 0,
                        angle1: 0.0,
                        angle2: 0.0,
                        position: Point::default(),
                        points: vec![],
                    };
                    let mut x = 0i16;
                    let mut y = 0i16;
                    let mut i =
                        self.varpscan(local, &buf, 0, &mut x, &mut ep, 0, offx, P_POSITION_X);
                    i = self.varpscan(local, &buf, i, &mut y, &mut ep, 0, offy, P_POSITION_Y);
                    a.position = Point::new(x, y);
                    let mut r = 0i16;
                    i = self.varscan(local, &buf, i, &mut r, &mut ep, P_RADIUS);
                    a.radius = r;
                    let ell = kw == "pellip" || kw == "nellip";
                    if ell {
                        let mut yy = 0i16;
                        i = self.varscan(local, &buf, i, &mut yy, &mut ep, P_MINOR_AXIS);
                        a.yaxis = yy;
                    }
                    let mut a1 = 0.0f32;
                    i = self.varfscan(local, &buf, i, &mut a1, &mut ep, P_ANGLE1, None);
                    let mut a2 = 0.0f32;
                    self.varfscan(local, &buf, i, &mut a2, &mut ep, P_ANGLE2, None);
                    a.angle1 = a1;
                    a.angle2 = a2;
                    if !ell {
                        a.yaxis = a.radius;
                    }
                    if kw == "arcn" || kw == "nellip" {
                        a.radius = -a.radius;
                        std::mem::swap(&mut a.angle1, &mut a.angle2);
                    }
                    a.calc();
                    let temppoint = startpoint;
                    if let Some(l) = a.points.last() {
                        startpoint = Point::new(
                            rxc_geom::to_short(l.x as f64),
                            rxc_geom::to_short(l.y as f64),
                        );
                    }
                    decompose_arc(&mut path, a, curcolor, Some(temppoint));
                    cur_path = Some((pe, path));
                }
                "curveto" => {
                    let Some((mut pe, mut path)) = cur_path.take() else {
                        continue;
                    };
                    let partidx = path.parts.len();
                    for e in [&epptrx, &epptry].into_iter().flatten() {
                        let mut n = e.clone();
                        n.pdata = EParamData::PathPt(partidx as i16, 0);
                        pe.passed.insert(0, n);
                    }
                    let mut ep2 = Vec::new();
                    let (px, py, _k) = self.addto(local, &buf, keyptr, &mut ep2, offx, offy);
                    let nparts = partidx + 1;
                    let mut ctrl = [Point::default(); 4];
                    let mut li = 0;
                    for (ci, c) in ctrl.iter_mut().enumerate().skip(1) {
                        let mut vx = 0i16;
                        let mut vy = 0i16;
                        let (a, ex) = self.varpathscan(
                            local,
                            &buf,
                            li,
                            &mut vx,
                            &mut pe.passed,
                            Some(partidx),
                            nparts,
                            ci as i32,
                            offx + px as i32,
                            P_POSITION_X,
                        );
                        let (b, ey) = self.varpathscan(
                            local,
                            &buf,
                            a,
                            &mut vy,
                            &mut pe.passed,
                            Some(partidx),
                            nparts,
                            ci as i32,
                            offy + py as i32,
                            P_POSITION_Y,
                        );
                        li = b;
                        *c = Point::new(vx, vy);
                        if ci == 3 {
                            epptrx = ex;
                            epptry = ey;
                        }
                    }
                    ctrl[0] = startpoint;
                    let mut sp = Spline {
                        style: UNCLOSED,
                        width: 1.0,
                        ctrl,
                        points: [FPoint::default(); rxc_geom::INTSEGS],
                    };
                    sp.calc();
                    startpoint = ctrl[3];
                    let mut e = Element::new(curcolor, Kind::Spline(sp));
                    e.passed = ep2;
                    path.parts.push(e);
                    cur_path = Some((pe, path));
                }
                "xcarc" | "ellipse" => {
                    let mut ep = Vec::new();
                    let mut a = Arc {
                        style: 0,
                        width: 1.0,
                        radius: 0,
                        yaxis: 0,
                        angle1: 0.0,
                        angle2: 0.0,
                        position: Point::default(),
                        points: vec![],
                    };
                    if kw == "xcarc" && self.version_lt("1.5") {
                        let v: Vec<f64> = scan_numbers(&buf, 7);
                        a.position = Point::new(
                            (v.first().copied().unwrap_or(0.0) as i32 - offx) as i16,
                            (v.get(1).copied().unwrap_or(0.0) as i32 - offy) as i16,
                        );
                        a.radius = v.get(2).copied().unwrap_or(0.0) as i16;
                        a.angle1 = v.get(3).copied().unwrap_or(0.0) as f32;
                        a.angle2 = v.get(4).copied().unwrap_or(0.0) as f32;
                        a.width = v.get(5).copied().unwrap_or(1.0) as f32;
                        a.style = v.get(6).copied().unwrap_or(0.0) as u16;
                    } else {
                        let mut st = 0i16;
                        let mut i = self.varscan(local, &buf, 0, &mut st, &mut ep, P_STYLE);
                        a.style = st as u16;
                        let mut w = 1.0f32;
                        i = self.varfscan(local, &buf, i, &mut w, &mut ep, P_LINEWIDTH, None);
                        a.width = w;
                        let (mut x, mut y) = (0i16, 0i16);
                        i = self.varpscan(local, &buf, i, &mut x, &mut ep, 0, offx, P_POSITION_X);
                        i = self.varpscan(local, &buf, i, &mut y, &mut ep, 0, offy, P_POSITION_Y);
                        a.position = Point::new(x, y);
                        let mut r = 0i16;
                        i = self.varscan(local, &buf, i, &mut r, &mut ep, P_RADIUS);
                        a.radius = r;
                        if kw == "ellipse" {
                            let mut yy = 0i16;
                            i = self.varscan(local, &buf, i, &mut yy, &mut ep, P_MINOR_AXIS);
                            a.yaxis = yy;
                        }
                        let mut a1 = 0.0f32;
                        i = self.varfscan(local, &buf, i, &mut a1, &mut ep, P_ANGLE1, None);
                        let mut a2 = 0.0f32;
                        self.varfscan(local, &buf, i, &mut a2, &mut ep, P_ANGLE2, None);
                        a.angle1 = a1;
                        a.angle2 = a2;
                    }
                    if kw == "xcarc" {
                        a.yaxis = a.radius;
                    }
                    a.calc();
                    if let Some(ck) = &colorkey {
                        ep.insert(0, EParam::new(ck));
                    }
                    let mut e = Element::new(curcolor, Kind::Arc(a));
                    e.passed = ep;
                    self.push_part(local, e);
                }
                "polygon" | "wire" => {
                    let mut ep = Vec::new();
                    let mut poly = Polygon {
                        style: UNCLOSED,
                        width: 1.0,
                        points: vec![],
                    };
                    let mut number: i16 = 2;
                    let mut li = 0usize;
                    let (mut px, mut py) = (0i16, 0i16);
                    if kw == "polygon" {
                        let mut k = keyptr;
                        if self.version_lt("1.5") {
                            k = back_token(&buf, k);
                            poly.style = scan_short(&buf, k).map(|r| r.value as u16).unwrap_or(0);
                            k = back_token(&buf, k);
                            poly.width = scan_float(&buf, k).map(|r| r.value).unwrap_or(1.0);
                        }
                        let (ax, ay, k2) = self.addto(local, &buf, k, &mut ep, offx, offy);
                        px = ax;
                        py = ay;
                        number = scan_short(&buf, k2).map(|r| r.value).unwrap_or(0);
                        if !self.version_lt("1.5") {
                            let mut st = 0i16;
                            li = self.varscan(local, &buf, li, &mut st, &mut ep, P_STYLE);
                            poly.style = st as u16;
                            let mut w = 1.0f32;
                            li = self.varfscan(local, &buf, li, &mut w, &mut ep, P_LINEWIDTH, None);
                            poly.width = w;
                        }
                    }
                    let color = if poly.style & BBOX != 0 {
                        BBOXCOLOR
                    } else {
                        curcolor
                    };
                    let n = (number.max(0) as usize).min(1 << 15);
                    for pi in 0..n {
                        let (mut x, mut y) = (0i16, 0i16);
                        li = self.varpscan(
                            local,
                            &buf,
                            li,
                            &mut x,
                            &mut ep,
                            pi as i32,
                            offx + px as i32,
                            P_POSITION_X,
                        );
                        li = self.varpscan(
                            local,
                            &buf,
                            li,
                            &mut y,
                            &mut ep,
                            pi as i32,
                            offy + py as i32,
                            P_POSITION_Y,
                        );
                        poly.points.push(Point::new(x, y));
                    }
                    if let Some(ck) = &colorkey {
                        ep.insert(0, EParam::new(ck));
                    }
                    let mut e = Element::new(color, Kind::Polygon(poly));
                    e.passed = ep;
                    self.push_part(local, e);
                }
                "spline" => {
                    let mut ep = Vec::new();
                    let mut sp = Spline {
                        style: 0,
                        width: 1.0,
                        ctrl: [Point::default(); 4],
                        points: [FPoint::default(); rxc_geom::INTSEGS],
                    };
                    if self.version_lt("1.5") {
                        let v = scan_numbers(&buf, 10);
                        let g = |i: usize| v.get(i).copied().unwrap_or(0.0);
                        sp.width = g(0) as f32;
                        sp.ctrl[1] =
                            Point::new((g(1) as i32 - offx) as i16, (g(2) as i32 - offy) as i16);
                        sp.ctrl[2] =
                            Point::new((g(3) as i32 - offx) as i16, (g(4) as i32 - offy) as i16);
                        sp.ctrl[3] =
                            Point::new((g(5) as i32 - offx) as i16, (g(6) as i32 - offy) as i16);
                        sp.ctrl[0] =
                            Point::new((g(7) as i32 - offx) as i16, (g(8) as i32 - offy) as i16);
                        sp.style = g(9) as u16;
                    } else {
                        let (px, py, _) = self.addto(local, &buf, keyptr, &mut ep, offx, offy);
                        let mut st = 0i16;
                        let mut i = self.varscan(local, &buf, 0, &mut st, &mut ep, P_STYLE);
                        sp.style = st as u16;
                        let mut w = 1.0f32;
                        i = self.varfscan(local, &buf, i, &mut w, &mut ep, P_LINEWIDTH, None);
                        sp.width = w;
                        for ci in [1usize, 2, 3, 0] {
                            let (mut x, mut y) = (0i16, 0i16);
                            i = self.varpscan(
                                local,
                                &buf,
                                i,
                                &mut x,
                                &mut ep,
                                ci as i32,
                                offx + px as i32,
                                P_POSITION_X,
                            );
                            i = self.varpscan(
                                local,
                                &buf,
                                i,
                                &mut y,
                                &mut ep,
                                ci as i32,
                                offy + py as i32,
                                P_POSITION_Y,
                            );
                            sp.ctrl[ci] = Point::new(x, y);
                        }
                    }
                    sp.calc();
                    if let Some(ck) = &colorkey {
                        ep.insert(0, EParam::new(ck));
                    }
                    let mut e = Element::new(curcolor, Kind::Spline(sp));
                    e.passed = ep;
                    self.push_part(local, e);
                }
                "graphic" => {
                    // "/name scale rot x y graphic": image data must have been read
                    let rest = buf.get(1..).unwrap_or(&[]);
                    let found = self
                        .doc
                        .images
                        .iter()
                        .position(|im| rest.starts_with(im.filename.as_bytes()));
                    match found {
                        Some(ii) => {
                            let fl = self
                                .doc
                                .images
                                .get(ii)
                                .map(|im| im.filename.len())
                                .unwrap_or(0);
                            if let Some(im) = self.doc.images.get_mut(ii) {
                                im.refcount += 1;
                            }
                            let mut ep = Vec::new();
                            let mut g = Graphic {
                                position: Point::default(),
                                rotation: 0.0,
                                scale: 1.0,
                                image: ii,
                            };
                            let mut i = 1 + fl + 1;
                            i = self.varfscan(local, &buf, i, &mut g.scale, &mut ep, P_SCALE, None);
                            i = self.varfscan(
                                local,
                                &buf,
                                i,
                                &mut g.rotation,
                                &mut ep,
                                P_ROTATION,
                                None,
                            );
                            let (mut x, mut y) = (0i16, 0i16);
                            i = self.varpscan(
                                local,
                                &buf,
                                i,
                                &mut x,
                                &mut ep,
                                0,
                                offx,
                                P_POSITION_X,
                            );
                            self.varpscan(local, &buf, i, &mut y, &mut ep, 0, offy, P_POSITION_Y);
                            g.position = Point::new(x, y);
                            if let Some(ck) = &colorkey {
                                ep.insert(0, EParam::new(ck));
                            }
                            let mut e = Element::new(curcolor, Kind::Graphic(g));
                            e.passed = ep;
                            self.push_part(local, e);
                        }
                        None => {
                            let name = word(rest, 0, 200);
                            self.msg(format!("Error:  No graphic data for \"{name}\"."));
                        }
                    }
                }
                "fontset" => {
                    tmpscale = scan_float(&buf, 0).map(|r| r.value).unwrap_or(0.0);
                    // "%f %*c%99s"
                    let after = scan_float(&buf, 0).map(|r| r.end).unwrap_or(0);
                    let j = skip_all_ws(&buf, after) + 1;
                    let name = word(&buf, j, 99);
                    tmpfont = self.doc.font_index(&name).map(|x| x as i32).unwrap_or(-1);
                }
                "label" | "pinlabel" | "pinglobal" | "infolabel" => {
                    self.read_label(
                        local,
                        &buf,
                        keyptr,
                        kw,
                        curcolor,
                        offx,
                        offy,
                        &mut tmpfont,
                        tmpscale,
                        &colorkey,
                    );
                }
                "is_schematic" => {
                    let mut i = 0;
                    while at(&buf, i) == b' ' {
                        i += 1;
                    }
                    let name = s(&parse_ps_string(
                        buf.get(i + 1..).unwrap_or(&[]),
                        49,
                        false,
                        false,
                    ));
                    self.checksym(local, &name);
                }
                "bbox" => {
                    let mut i = 0;
                    while at(&buf, i) == b' ' {
                        i += 1;
                    }
                    if at(&buf, i) != b'%' {
                        self.msg("Illegal bbox.");
                        retstr.clear();
                        return true;
                    }
                    let v = scan_numbers(buf.get(i + 1..).unwrap_or(&[]), 4);
                    let g = |k: usize| v.get(k).copied().unwrap_or(0.0);
                    let bb = BBox {
                        lowerleft: Point::new(g(0) as i16, g(1) as i16),
                        width: g(2) as i64 as u16,
                        height: g(3) as i64 as u16,
                    };
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.bbox = bb;
                    }
                    if mode != FONTLIB {
                        let ll = bb.lowerleft;
                        let w = bb.width as i32;
                        let h = bb.height as i32;
                        let pts = vec![
                            ll,
                            Point::new((ll.x as i32 + w) as i16, ll.y),
                            Point::new((ll.x as i32 + w) as i16, (ll.y as i32 + h) as i16),
                            Point::new(ll.x, (ll.y as i32 + h) as i16),
                        ];
                        let mut e = Element::new(
                            FIXEDBBOXCOLOR,
                            Kind::Polygon(Polygon {
                                style: FIXEDBBOX,
                                width: 1.0,
                                points: pts,
                            }),
                        );
                        if let Some(ck) = &colorkey {
                            e.passed.insert(0, EParam::new(ck));
                        }
                        self.push_part(local, e);
                    }
                }
                "hidden" => {
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.hidden = true;
                    }
                }
                "libinst" => {
                    let mut i = keyptr;
                    while i > 0 && at(&buf, i) != b'/' {
                        i -= 1;
                    }
                    let name = s(&parse_ps_string(
                        buf.get(i + 1..).unwrap_or(&[]),
                        79,
                        false,
                        false,
                    ));
                    self.new_library_instance(mode - LIBRARY, &name, &buf, deftech);
                }
                "{" => {
                    let mut i = 0;
                    while at(&buf, i) == b' ' {
                        i += 1;
                    }
                    if at(&buf, i) != b'/' {
                        temp = continue_line(&mut buffer);
                        continue;
                    }
                    let name = s(&parse_ps_string(
                        buf.get(i + 1..).unwrap_or(&[]),
                        79,
                        false,
                        false,
                    ));
                    let (newobj, redef) = self.new_library_object(mode, &name, deftech);
                    if self.objectread(newobj, 0, 0, mode, retstr, curcolor, deftech) {
                        *retstr = buf.iter().take(149).copied().collect();
                        return true;
                    } else if self.library_object_unique(mode, newobj, &redef) {
                        self.add_object_to_library(mode, newobj);
                    }
                }
                "def" => {
                    *retstr = buf.iter().take(149).copied().collect();
                    return false;
                }
                "loadfontencoding" => {
                    if let Some(p) = buf.iter().position(|&c| c == b'%') {
                        let name = word(&buf, p + 1, 149);
                        if at(&buf, p + 1) != b'%' {
                            crate::fonts::loadfontfile(self.doc, self.env, &name);
                        }
                    }
                }
                "loadlibrary" => {
                    // deprecated; library files are loaded by scripts instead
                    self.msg("Warning:  \"loadlibrary\" in file ignored.");
                }
                "beginparm" => {
                    let mut k = keyptr.saturating_sub(1);
                    while k > 0 && at(&buf, k) == b' ' {
                        k -= 1;
                    }
                    while k > 0 && at(&buf, k).is_ascii_digit() {
                        k -= 1;
                    }
                    let tmpnum = scan_short(&buf, k).map(|r| r.value).unwrap_or(0);
                    let mut li = skip_all_ws(&buf, 0);
                    if (0..256).contains(&tmpnum) {
                        for pi in 0..tmpnum {
                            let key = format!("v{}", pi + 1);
                            let c = at(&buf, li);
                            let op = if c == b'(' || c == b'{' {
                                let end = find_delimiter(&buf, li) + 1;
                                let mut st = li;
                                if c == b'{' {
                                    st += 1;
                                }
                                let body = buf.get(st..end.min(buf.len())).unwrap_or(&[]).to_vec();
                                let mut parts = Vec::new();
                                self.readlabel(local, &body, &mut parts);
                                parts.push(StringPart::ParamEnd);
                                li = skip_all_ws(&buf, end);
                                OParam {
                                    key,
                                    which: P_SUBSTRING,
                                    value: ParamValue::String(parts),
                                }
                            } else {
                                let v = scan_float(&buf, li).map(|r| r.value).unwrap_or(0.0);
                                li = advance_token(&buf, li);
                                OParam {
                                    key,
                                    which: 0,
                                    value: ParamValue::Float(v),
                                }
                            };
                            if let Some(o) = self.doc.obj_mut(local) {
                                o.params.insert(0, op);
                            }
                        }
                    }
                }
                "nonetwork" => {
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.valid = true;
                        o.schemtype = NONETWORK;
                    }
                }
                "trivial" => {
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.schemtype = TRIVIAL;
                    }
                }
                "begingate" => {
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.params.clear();
                    }
                    let mut dummy = Vec::new();
                    self.readparams(None, None, &mut dummy, local, &buf);
                }
                "%%Trailer" | "EndLib" => break,
                "restore" | "grestore" | "endgate" | "xyarray" => {}
                _ => {
                    let t = skip_all_ws(&buf, 0);
                    if at(&buf, t) == b'%' {
                        if buf.get(t..).is_some_and(|x| x.starts_with(b"%%Page:")) {
                            *retstr = buf.iter().take(149).copied().collect();
                            return true;
                        } else if buf.get(t..).is_some_and(|x| x.starts_with(b"%imagedata")) {
                            let w = scan_int(&buf, t + 10).map(|r| r.value).unwrap_or(0);
                            let h = scan_int(&buf, t + 10)
                                .and_then(|r| scan_int(&buf, r.end))
                                .map(|r| r.value)
                                .unwrap_or(0);
                            self.readimagedata(w, h);
                        }
                        continue;
                    }
                    if !self
                        .read_instance(local, &buf, &keyword, mode, curcolor, offx, offy, &colorkey)
                    {
                        temp = continue_line(&mut buffer);
                    }
                }
            }
        }
        *retstr = buffer.iter().take(149).copied().collect();
        true
    }

    fn push_part(&mut self, local: ObjId, e: Element) {
        if let Some(o) = self.doc.obj_mut(local) {
            o.parts.push(e.into());
        }
    }

    /// Label line: "(segments) ... nsegs anchor rot scale x y label".
    #[allow(clippy::too_many_arguments)]
    fn read_label(
        &mut self,
        local: ObjId,
        buf: &[u8],
        keyptr: usize,
        kw: &str,
        curcolor: i32,
        offx: i32,
        offy: i32,
        tmpfont: &mut i32,
        tmpscale: f32,
        colorkey: &Option<String>,
    ) {
        let mut ep = Vec::new();
        let mut lab = Label {
            position: Point::default(),
            rotation: 0.0,
            scale: 1.0,
            anchor: 0,
            pin: 0,
            string: Vec::new(),
        };
        let ntok = if self.version_lt("2.3") { 5 } else { 6 };
        let mut lp = keyptr.saturating_sub(1);
        for _ in 0..ntok {
            while lp > 0 && at(buf, lp) == b' ' {
                lp -= 1;
            }
            while lp > 0 && at(buf, lp) != b' ' {
                lp -= 1;
            }
        }
        if buf.get(lp..).is_some_and(|t| t.contains(&b'.')) && self.version_lt("2.3") {
            self.msg(format!(
                "Error:  File version claims to be {}, but has version {} labels",
                self.doc.version, PROG_VERSION
            ));
            self.doc.version = PROG_VERSION.to_string();
            while lp > 0 && at(buf, lp) == b' ' {
                lp -= 1;
            }
            while lp > 0 && at(buf, lp) != b' ' {
                lp -= 1;
            }
        }
        let strend = lp;
        if self.version_lt("2.3") {
            // "%*s %hd %hf %hd %hd": anchor, rotation (short read as float garbage), x, y
            let mut i = advance_token(buf, skip_all_ws(buf, lp));
            let a = scan_short(buf, i);
            lab.anchor = a.map(|r| r.value as u16).unwrap_or(0);
            i = a.map(|r| r.end).unwrap_or(i);
            let r = scan_float(buf, i);
            lab.rotation = r.map(|r| r.value).unwrap_or(0.0);
            i = r.map(|r| r.end).unwrap_or(i);
            let x = scan_short(buf, i);
            i = x.map(|r| r.end).unwrap_or(i);
            let y = scan_short(buf, i);
            lab.position = Point::new(
                (x.map(|r| r.value).unwrap_or(0) as i32 - offx) as i16,
                (y.map(|r| r.value).unwrap_or(0) as i32 - offy) as i16,
            );
        } else {
            let mut i = advance_token(buf, lp + 1);
            i = self.varscan_u(local, buf, i, &mut lab.anchor, &mut ep, P_ANCHOR);
            i = self.varfscan(local, buf, i, &mut lab.rotation, &mut ep, P_ROTATION, None);
            i = self.varfscan(local, buf, i, &mut lab.scale, &mut ep, P_SCALE, None);
            let (mut x, mut y) = (0i16, 0i16);
            i = self.varpscan(local, buf, i, &mut x, &mut ep, 0, offx, P_POSITION_X);
            self.varpscan(local, buf, i, &mut y, &mut ep, 0, offy, P_POSITION_Y);
            lab.position = Point::new(x, y);
        }
        if self.version_lt("2.4") {
            lab.rotation = -lab.rotation;
        }
        let mut guard = 0;
        while lab.rotation < 0.0 && guard < 1000 {
            lab.rotation += 360.0;
            guard += 1;
        }
        let mut color = curcolor;
        match kw {
            "pinlabel" => lab.pin = LOCAL,
            "pinglobal" => lab.pin = GLOBAL,
            "infolabel" => {
                if local != self.top {
                    if let Some(o) = self.doc.obj_mut(local) {
                        o.schemtype = FUNDAMENTAL;
                    }
                }
                lab.pin = INFO;
                if curcolor == DEFAULTCOLOR {
                    color = INFOLABELCOLOR;
                }
            }
            _ => {}
        }
        let mut start = 0;
        if buf.starts_with(b"mark") {
            start = 4;
        }
        let src = buf.get(start..strend.max(start)).unwrap_or(&[]).to_vec();
        let mut parts = Vec::new();
        self.readlabel(local, &src, &mut parts);
        {
            let mut tmp = lab.clone();
            tmp.string = std::mem::take(&mut parts);
            rxc_text::margin::check_margin_stop(self.doc, &mut tmp, false);
            parts = tmp.string;
        }
        if self.version_lt("2.3") {
            if let Some(StringPart::Scale(sc)) = parts.get(1).cloned() {
                lab.scale = sc;
                delete_part(&mut parts, 1);
            } else {
                lab.scale = if tmpscale != 0.0 { 0.0 } else { 1.0 };
            }
        }
        if !matches!(parts.first(), Some(StringPart::Font(_))) {
            if *tmpfont == -1 {
                self.msg("Error:  Label with no font designator?");
                *tmpfont = 0;
            }
            parts.insert(0, StringPart::Font(*tmpfont));
        }
        self.cleanuplabel(&mut parts);
        lab.string = parts;
        if let Some(ck) = colorkey {
            ep.insert(0, EParam::new(ck));
        }
        let mut e = Element::new(color, Kind::Label(lab));
        e.passed = ep;
        self.push_part(local, e);
    }

    /// An object instance line ("scale rot x y [params] name"). Returns false if the
    /// keyword is not a known object (then the line is a continuation).
    #[allow(clippy::too_many_arguments)]
    fn read_instance(
        &mut self,
        local: ObjId,
        buf: &[u8],
        keyword: &str,
        mode: i32,
        curcolor: i32,
        offx: i32,
        offy: i32,
        colorkey: &Option<String>,
    ) -> bool {
        let key = s(&parse_ps_string(keyword.as_bytes(), 79, false, false));
        let matchtech = key.contains("::");
        let nlibs = if mode == FONTLIB {
            1
        } else {
            self.doc.libs.len()
        };
        for k in 0..nlibs {
            let objs = if mode == FONTLIB {
                self.doc.fontlib.objects.clone()
            } else {
                self.doc
                    .libs
                    .get(k)
                    .map(|l| l.objects.clone())
                    .unwrap_or_default()
            };
            for libobj in objs {
                let fullname = self.doc.name(libobj).to_string();
                let (libobjname, had_prefix) = if !matchtech {
                    match fullname.find("::") {
                        Some(p) => (fullname[p + 2..].to_string(), Some(p)),
                        None => (fullname.clone(), None),
                    }
                } else {
                    (fullname.clone(), None)
                };
                if !objname_eq(&key, &libobjname) {
                    continue;
                }
                if key != libobjname {
                    let is_alias = self
                        .doc
                        .aliases
                        .iter()
                        .any(|a| a.baseobj == libobj && a.aliases.iter().any(|x| x == &key));
                    if !is_alias {
                        continue;
                    }
                }
                // No prefix in the file must match a null prefix in the library object
                // (files newer than 3.7).
                if !matchtech
                    && had_prefix != Some(0)
                    && compare_version(&self.doc.version, "3.7") > 0
                {
                    continue;
                }
                let (bbox, _) = self
                    .doc
                    .obj(libobj)
                    .map(|o| (o.bbox, ()))
                    .unwrap_or_default();
                let mut inst = Instance {
                    style: LINE_INVARIANT,
                    position: Point::default(),
                    rotation: 0.0,
                    scale: 1.0,
                    thisobject: libobj,
                    params: Vec::new(),
                    bbox,
                    schembbox: None,
                };
                let mut ep = Vec::new();
                let mut style = LINE_INVARIANT;
                let mut i = self.varfscan(
                    local,
                    buf,
                    0,
                    &mut inst.scale,
                    &mut ep,
                    P_SCALE,
                    Some(&mut style),
                );
                if self.version_lt("3.7") && inst.scale != 1.0 {
                    style = NORMAL;
                }
                // (a "/sv" token clears LINE_INVARIANT inside varfscan)
                let mut st2 = style;
                i = self.varfscan(
                    local,
                    buf,
                    i,
                    &mut inst.rotation,
                    &mut ep,
                    P_ROTATION,
                    Some(&mut st2),
                );
                style = st2;
                let (mut x, mut y) = (0i16, 0i16);
                i = self.varpscan(local, buf, i, &mut x, &mut ep, 0, offx, P_POSITION_X);
                i = self.varpscan(local, buf, i, &mut y, &mut ep, 0, offy, P_POSITION_Y);
                inst.position = Point::new(x, y);
                if at(buf, i) == b'/' && buf.get(i..).is_some_and(|t| t.starts_with(b"/nn")) {
                    style |= INST_NONETLIST;
                }
                inst.style = style;
                if self.version_lt("2.4") {
                    if inst.rotation < 0.0 {
                        inst.scale = -inst.scale;
                        inst.rotation += 1.0;
                    }
                    inst.rotation = -inst.rotation;
                }
                let mut guard = 0;
                while inst.rotation > 360.0 && guard < 1000 {
                    inst.rotation -= 360.0;
                    guard += 1;
                }
                while inst.rotation < 0.0 && guard < 2000 {
                    inst.rotation += 360.0;
                    guard += 1;
                }
                if let Some(ck) = colorkey {
                    ep.insert(0, EParam::new(ck));
                }
                self.readparams(Some(local), Some(&mut inst), &mut ep, libobj, buf);
                rxc_text::bbox::calcbboxinst(self.doc, &mut inst, self.eval);
                let mut e = Element::new(curcolor, Kind::Instance(inst));
                e.passed = ep;
                self.push_part(local, e);
                return true;
            }
        }
        false
    }

    /// `readimagedata`: hex or ASCII85 (+ optional Flate) image data.
    fn readimagedata(&mut self, width: i32, height: i32) {
        let w = width.clamp(0, 1 << 14) as u32;
        let h = height.clamp(0, 1 << 14) as u32;
        let ilen = (3 * w as usize).saturating_mul(h as usize);
        let mut header = self.src.fgets(149).unwrap_or_default();
        let ascii85 = contains(&header, b"ASCII85Decode");
        let flate = contains(&header, b"FlateDecode");
        let mut guard = 0;
        while !contains(&header, b"ReusableStreamDecode") && guard < 100 {
            match self.src.fgets(149) {
                Some(l) => header = l,
                None => break,
            }
            guard += 1;
        }
        let mut data: Vec<u8> = Vec::new();
        // gather encoded text up to '~>' (ASCII85) or enough hex digits
        let mut text: Vec<u8> = Vec::new();
        while let Some(l) = self.src.fgets(149) {
            let done = if ascii85 { l.contains(&b'~') } else { false };
            text.extend(l.iter().filter(|c| !is_space(**c)));
            if done || (!ascii85 && text.len() >= ilen * 2) {
                break;
            }
            if text.len() > MAX_FILE {
                break;
            }
        }
        if ascii85 {
            data = crate::codec::ascii85_decode(&text);
        } else {
            let mut it = text.chunks(2);
            while data.len() < ilen {
                match it.next() {
                    Some(p) if p.len() == 2 => {
                        data.push(u8::from_str_radix(&s(p), 16).unwrap_or(0))
                    }
                    _ => break,
                }
            }
        }
        if flate {
            data = crate::codec::inflate(&data, ilen).unwrap_or_default();
        }
        data.resize(ilen, 0);
        let _def = self.src.fgets(149);
        let nameline = self.src.fgets(149).unwrap_or_default();
        let end = nameline
            .iter()
            .position(|c| is_space(*c))
            .unwrap_or(nameline.len());
        let filename = s(nameline.get(1..end).unwrap_or(&[]));
        for _ in 0..5 {
            let _ = self.src.fgets(149);
        }
        self.doc.images.push(Image {
            filename,
            width: w,
            height: h,
            rgb: data.into(),
            refcount: 0,
        });
    }

    // ------------------------------------------------------------ libraries

    /// `new_library_object`: create an object for a definition, find same-named ones.
    fn new_library_object(
        &mut self,
        mode: i32,
        name: &str,
        deftech: Option<&str>,
    ) -> (ObjId, Vec<ObjId>) {
        let fullname = if name.contains("::") {
            name.to_string()
        } else {
            match deftech {
                None => format!("::{name}"),
                Some(t) => format!("{t}::{name}"),
            }
        };
        let mut o = Object::new(&fullname);
        o.schemtype = if mode == FONTLIB { GLYPH } else { SYMBOL };
        let id = self.doc.add_object(o);
        // redefinitions: prepended in search order
        let mut redef = Vec::new();
        if mode == FONTLIB {
            for &l in &self.doc.fontlib.objects {
                if objname_eq(&fullname, self.doc.name(l)) {
                    redef.insert(0, l);
                }
            }
        } else {
            for lib in &self.doc.libs {
                for &l in &lib.objects {
                    if objname_eq(&fullname, self.doc.name(l)) {
                        redef.insert(0, l);
                    }
                }
            }
        }
        // add to the library list now (C reallocs and increments the count)
        if mode == FONTLIB {
            self.doc.fontlib.objects.push(id);
        } else if let Some(lib) = self.doc.libs.get_mut((mode - LIBRARY).max(0) as usize) {
            lib.objects.push(id);
        }
        if mode != FONTLIB {
            if let Some(p) = fullname.find("::") {
                add_new_technology(self.doc, Some(&fullname[..p]), None);
            }
        }
        (id, redef)
    }

    fn remove_from_lib(&mut self, mode: i32, id: ObjId) {
        if mode == FONTLIB {
            self.doc.fontlib.objects.retain(|&x| x != id);
        } else if let Some(lib) = self.doc.libs.get_mut((mode - LIBRARY).max(0) as usize) {
            lib.objects.retain(|&x| x != id);
        }
        if let Some(o) = self.doc.obj_mut(id) {
            o.destroyed = true;
            o.parts.clear();
        }
    }

    /// `library_object_unique`
    fn library_object_unique(&mut self, mode: i32, newobj: ObjId, redef: &[ObjId]) -> bool {
        for &old in redef {
            rxc_model::params::opsubstitute(self.doc, old, None, self.eval);
            rxc_model::params::opsubstitute(self.doc, newobj, None, self.eval);
            if objcompare(self.doc, newobj, old) {
                let newname = self.doc.name(newobj).to_string();
                addalias(self.doc, old, &newname);
                let ss = self.doc.obj(newobj).and_then(|o| o.symschem);
                if let Some(ss) = ss {
                    if let Some(o) = self.doc.obj_mut(old) {
                        o.symschem = Some(ss);
                    }
                    if let Some(o) = self.doc.obj_mut(ss) {
                        o.symschem = Some(old);
                    }
                }
                self.remove_from_lib(mode, newobj);
                return false;
            } else if self.doc.name(newobj) == self.doc.name(old) {
                let tech = self
                    .doc
                    .obj(newobj)
                    .and_then(|o| o.technology().map(str::to_string));
                let replace = tech
                    .and_then(|t| self.doc.technology(&t).map(|x| x.flags & TECH_REPLACE != 0))
                    .unwrap_or(false);
                if replace {
                    self.remove_from_lib(mode, newobj);
                    return false;
                }
                checkname(self.doc, old);
                return true;
            }
        }
        true
    }

    /// `add_object_to_library`
    fn add_object_to_library(&mut self, mode: i32, newobj: ObjId) {
        if mode == FONTLIB {
            return;
        }
        let li = (mode - LIBRARY).max(0) as usize;
        let mut inst = instance_defaults(self.doc, newobj);
        rxc_text::bbox::calcbboxinst(self.doc, &mut inst, self.eval);
        rxc_text::bbox::calcbboxvalues(self.doc, newobj, self.eval);
        if let Some(lib) = self.doc.libs.get_mut(li) {
            lib.instlist.push((inst, false));
        }
    }

    /// `new_library_instance` ("libinst" line in a library file)
    fn new_library_instance(&mut self, li: i32, objname: &str, buf: &[u8], deftech: Option<&str>) {
        let fullname = if objname.contains("::") {
            objname.to_string()
        } else {
            match deftech {
                None => format!("::{objname}"),
                Some(t) => format!("{t}::{objname}"),
            }
        };
        let Some(lib) = self.doc.libs.get(li.max(0) as usize) else {
            return;
        };
        let Some(&libobj) = lib.objects.iter().find(|&&o| self.doc.name(o) == fullname) else {
            return;
        };
        let mut inst = instance_defaults(self.doc, libobj);
        rxc_text::bbox::calcbboxinst(self.doc, &mut inst, self.eval);
        let local = self.top;
        let mut ep = Vec::new();
        let mut i = skip_all_ws(buf, 0);
        if at(buf, i) != b'<' {
            i = self.varfscan(local, buf, i, &mut inst.scale, &mut ep, P_SCALE, None);
            i = self.varfscan(local, buf, i, &mut inst.rotation, &mut ep, P_ROTATION, None);
        }
        let rest = buf.get(i..).unwrap_or(&[]).to_vec();
        self.readparams(None, Some(&mut inst), &mut ep, libobj, &rest);
        if let Some(lib) = self.doc.libs.get_mut(li.max(0) as usize) {
            lib.instlist.push((inst, true));
        }
    }

    /// Warn about symbol pins with no matching schematic pin (end of a page).
    fn check_symbol_pins(&mut self, local: ObjId) {
        let Some(sym) = self.doc.obj(local).and_then(|o| o.symschem) else {
            return;
        };
        let Some(symobj) = self.doc.obj(sym) else {
            return;
        };
        let Some(page) = self.doc.obj(local) else {
            return;
        };
        let mut warnings = Vec::new();
        for e in &symobj.parts {
            if let Kind::Label(pl) = &e.kind {
                if pl.pin != LOCAL {
                    continue;
                }
                let found = page.parts.iter().any(|g| matches!(&g.kind, Kind::Label(l) if l.pin == LOCAL && crate::strcmp::stringcomprelaxed(&l.string, &pl.string)));
                if !found {
                    let t = s(&rxc_model::params::textprint_resolved(&pl.string));
                    if let Some(c) = t.find(':') {
                        let _ = c;
                    } else {
                        warnings.push(format!(
                            "Warning:  Unattached pin \"{t}\" in symbol {}",
                            symobj.name
                        ));
                    }
                }
            }
        }
        for w in warnings {
            self.msg(w);
        }
    }

    /// `checksym`: link a symbol to the page of the same (qualified) name.
    fn checksym(&mut self, sym: ObjId, cname: &str) {
        if self.doc.obj(sym).is_some_and(|o| o.symschem.is_some()) {
            return;
        }
        let pages: Vec<ObjId> = self.doc.pages.iter().filter_map(|p| p.object()).collect();
        for pg in pages {
            if compare_qualified(cname, self.doc.name(pg)) {
                if let Some(o) = self.doc.obj_mut(sym) {
                    o.symschem = Some(pg);
                    o.schemtype = SYMBOL;
                }
                if let Some(o) = self.doc.obj_mut(pg) {
                    o.symschem = Some(sym);
                    o.schemtype = PRIMARY;
                }
                return;
            }
        }
    }
}

/// `scan` of up to `n` numbers separated by whitespace (sscanf with %hd/%f fields).
fn scan_numbers(buf: &[u8], n: usize) -> Vec<f64> {
    let mut out = Vec::new();
    let mut i = 0;
    while out.len() < n {
        match scan_double(buf, i) {
            Some(r) => {
                out.push(r.value);
                i = r.end;
            }
            None => break,
        }
    }
    out
}

/// `continueline`: turn the line end into a space and return where the next read goes.
fn continue_line(buffer: &mut [u8]) -> usize {
    let mut lp = buffer
        .iter()
        .position(|&c| c == b'\n')
        .unwrap_or(buffer.len());
    if lp > 0 && lp < buffer.len() && buffer[lp] == b'\n' && buffer[lp - 1] == b'\r' {
        buffer[lp - 1] = b' ';
    }
    if lp < buffer.len() && buffer[lp] == b'\n' {
        buffer[lp] = b' ';
        lp += 1;
    }
    lp
}

/// `compare_qualified`
pub fn compare_qualified(str1: &str, str2: &str) -> bool {
    match str2.find("::") {
        None => str1 == str2,
        Some(p) => {
            if str1.contains("::") {
                str1 == str2
            } else {
                str1 == &str2[p + 2..]
            }
        }
    }
}

/// A default instance of an object (`instancedefaults`).
pub fn instance_defaults(doc: &Doc, obj: ObjId) -> Instance {
    Instance {
        style: LINE_INVARIANT,
        position: Point::default(),
        rotation: 0.0,
        scale: 1.0,
        thisobject: obj,
        params: Vec::new(),
        bbox: doc.obj(obj).map(|o| o.bbox).unwrap_or_default(),
        schembbox: None,
    }
}

/// `AddNewTechnology`: find or add a technology (list head = newest).
pub fn add_new_technology(
    doc: &mut Doc,
    technology: Option<&str>,
    filename: Option<&str>,
) -> Option<usize> {
    let local = match technology {
        None => {
            filename?;
            ""
        }
        Some(t) => t,
    };
    if let Some(i) = doc.technologies.iter().position(|t| t.technology == local) {
        if let Some(t) = doc.technologies.get_mut(i) {
            if t.filename.is_none() {
                if let Some(f) = filename {
                    t.filename = Some(f.to_string());
                }
            }
        }
        return Some(i);
    }
    doc.technologies.insert(
        0,
        Technology {
            flags: 0,
            technology: local.to_string(),
            filename: filename.map(str::to_string),
        },
    );
    Some(0)
}

/// `addalias`
pub fn addalias(doc: &mut Doc, obj: ObjId, newname: &str) -> bool {
    if doc.name(obj) == newname {
        return true;
    }
    let idx = match doc.aliases.iter().position(|a| a.baseobj == obj) {
        Some(i) => i,
        None => {
            doc.aliases.insert(
                0,
                Alias {
                    baseobj: obj,
                    aliases: Vec::new(),
                },
            );
            0
        }
    };
    match doc.aliases.get_mut(idx) {
        Some(a) if a.aliases.iter().any(|x| x == newname) => true,
        Some(a) => {
            a.aliases.insert(0, newname.to_string());
            false
        }
        None => false,
    }
}

/// `cleanupaliases`: forget aliases, strip leading underscores and re-check names.
pub fn cleanupaliases(doc: &mut Doc, mode: i32) {
    if doc.aliases.is_empty() {
        return;
    }
    doc.aliases.clear();
    let objs: Vec<ObjId> = if mode == FONTLIB {
        doc.fontlib.objects.clone()
    } else {
        doc.libs.iter().flat_map(|l| l.objects.clone()).collect()
    };
    for o in objs {
        if let Some(ob) = doc.obj_mut(o) {
            let t = ob.name.trim_start_matches('_').to_string();
            ob.name = t;
        }
        checkname(doc, o);
    }
}

/// `checkname` / `checkvalidname`: rename an object that conflicts with another.
pub fn checkname(doc: &mut Doc, obj: ObjId) -> bool {
    if doc.name(obj).is_empty() {
        doc.msg("Blank object name changed to default");
        if let Some(o) = doc.obj_mut(obj) {
            o.name = "user_object".into();
        }
    }
    let orig = doc.name(obj).to_string();
    let mut cur = orig.clone();
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 1000 {
            break;
        }
        let mut dupl = false;
        let all: Vec<ObjId> = doc.libs.iter().flat_map(|l| l.objects.clone()).collect();
        for l in all {
            if l == obj {
                continue;
            }
            let lname = doc.name(l).to_string();
            if cur == lname {
                cur = match cur.find("::") {
                    None => format!("::_{lname}"),
                    Some(p) => format!("{}_{}", &lname[..p + 2], &lname[p + 2..]),
                };
                dupl = true;
            }
        }
        for a in &doc.aliases {
            for al in &a.aliases {
                if &cur == al {
                    cur = format!("_{al}");
                    dupl = true;
                }
            }
        }
        if !dupl {
            break;
        }
    }
    if cur == orig {
        doc.msg(format!("Created new object {orig}"));
        false
    } else {
        doc.msg(format!(
            "Changed name from {orig} to {cur} to avoid conflict with existing object"
        ));
        if let Some(o) = doc.obj_mut(obj) {
            o.name = cur.chars().take(79).collect();
        }
        true
    }
}

fn elemcompare(a: &Element, b: &Element) -> bool {
    match (&a.kind, &b.kind) {
        (Kind::Arc(x), Kind::Arc(y)) => {
            x.position == y.position
                && x.style == y.style
                && x.width == y.width
                && x.radius.unsigned_abs() == y.radius.unsigned_abs()
                && x.yaxis == y.yaxis
                && x.angle1 == y.angle1
                && x.angle2 == y.angle2
        }
        (Kind::Spline(x), Kind::Spline(y)) => {
            x.style == y.style && x.width == y.width && x.ctrl == y.ctrl
        }
        (Kind::Polygon(x), Kind::Polygon(y)) => {
            x.style == y.style && x.width == y.width && x.points == y.points
        }
        _ => false,
    }
}

fn compare_single(a: &Element, b: &Element) -> bool {
    if a.type_code() != b.type_code() || a.flags != b.flags {
        return false;
    }
    match (&a.kind, &b.kind) {
        (Kind::Instance(x), Kind::Instance(y)) => {
            x.position == y.position
                && x.rotation == y.rotation
                && x.scale == y.scale
                && x.style == y.style
                && x.thisobject == y.thisobject
        }
        (Kind::Label(x), Kind::Label(y)) => {
            x.position == y.position
                && x.rotation == y.rotation
                && x.scale == y.scale
                && x.anchor == y.anchor
                && x.pin == y.pin
                && crate::strcmp::stringcomp(&x.string, &y.string)
        }
        (Kind::Path(x), Kind::Path(y)) => {
            x.parts.len() == y.parts.len()
                && x.style == y.style
                && x.width == y.width
                && x.parts.iter().zip(&y.parts).all(|(p, q)| elemcompare(p, q))
        }
        (Kind::Arc(_), _) | (Kind::Spline(_), _) | (Kind::Polygon(_), _) => elemcompare(a, b),
        _ => false,
    }
}

fn param_bits(v: &ParamValue) -> Option<u32> {
    match v {
        ParamValue::Int(i) => Some(*i as u32),
        ParamValue::Float(f) => Some(f.to_bits()),
        _ => None,
    }
}

/// `objcompare`: are two objects equivalent (same elements in any order, same params)?
pub fn objcompare(doc: &Doc, a: ObjId, b: ObjId) -> bool {
    let (Some(oa), Some(ob)) = (doc.obj(a), doc.obj(b)) else {
        return false;
    };
    if oa.parts.len() != ob.parts.len() {
        return false;
    }
    if oa.params.is_empty() != ob.params.is_empty() {
        return false;
    }
    for pa in &oa.params {
        let Some(pb) = ob.param(&pa.key) else {
            return false;
        };
        if pa.value.type_code() != pb.value.type_code() {
            return false;
        }
        match (&pa.value, &pb.value) {
            (ParamValue::String(x), ParamValue::String(y)) => {
                if !crate::strcmp::stringcomp(x, y) {
                    return false;
                }
            }
            (ParamValue::Expr(x), ParamValue::Expr(y)) => {
                if x != y {
                    return false;
                }
            }
            _ => {
                if param_bits(&pa.value) != param_bits(&pb.value) {
                    return false;
                }
            }
        }
    }
    let mut glist: Vec<&Element> = ob.parts.iter().map(|e| &**e).collect();
    for ea in &oa.parts {
        let mut hit = None;
        for (gi, g) in glist.iter().enumerate() {
            if ea.color == g.color && compare_single(ea, g) {
                hit = Some(gi);
                break;
            }
        }
        if let Some(gi) = hit {
            glist.remove(gi);
        }
    }
    if !glist.is_empty() {
        return false;
    }
    if let (Some(x), Some(y)) = (oa.symschem, ob.symschem) {
        if x != y {
            return false;
        }
    }
    true
}

/// `decomposearc`: replace an arc read inside a path by 1-4 Bezier curves (plus a line
/// from the previous point if it does not start there).
pub fn decompose_arc(path: &mut Path, mut arc: Arc, color: i32, startpoint: Option<Point>) {
    let mut reverse = false;
    if arc.radius < 0 {
        reverse = true;
        arc.radius = -arc.radius;
    }
    let fnc = (arc.angle2 - arc.angle1) / 90.0;
    let mut ncurves = fnc as i16;
    if fnc - (fnc as i32) as f32 > 0.01 {
        ncurves += 1;
    }
    let ncurves = ncurves.clamp(0, 64);
    let radfac = rxc_geom::RADFAC;
    let mut ang1 = 0.0f32;
    let mut ang2;
    for i in 0..ncurves {
        if reverse {
            ang1 = if i == 0 { arc.angle2 } else { ang1 - 90.0 };
            ang2 = if i == ncurves - 1 {
                arc.angle1
            } else {
                ang1 - 90.0
            };
        } else {
            ang1 = if i == 0 { arc.angle1 } else { ang1 + 90.0 };
            ang2 = if i == ncurves - 1 {
                arc.angle2
            } else {
                ang1 + 90.0
            };
        }
        let l1 = ang1 as f64 * radfac;
        let l2 = ang2 as f64 * radfac;
        let ry = arc.yaxis as f64;
        let rx = arc.radius as f64;
        let nu1 = (l1.sin() / ry).atan2(l1.cos() / rx);
        let nu2 = (l2.sin() / ry).atan2(l2.cos() / rx);
        let px = arc.position.x as f32;
        let py = arc.position.y as f32;
        let fr = arc.radius as f32;
        let fy = arc.yaxis as f32;
        let e1 = FPoint {
            x: px + fr * nu1.cos() as f32,
            y: py + fy * nu1.sin() as f32,
        };
        let e2 = FPoint {
            x: px + fr * nu2.cos() as f32,
            y: py + fy * nu2.sin() as f32,
        };
        let ep1 = FPoint {
            x: -fr * nu1.sin() as f32,
            y: fy * nu1.cos() as f32,
        };
        let ep2 = FPoint {
            x: -fr * nu2.sin() as f32,
            y: fy * nu2.cos() as f32,
        };
        let p1 = Point::new(e1.x.round() as i32 as i16, e1.y.round() as i32 as i16);
        let mut tansq = ((nu2 - nu1) / 2.0).tan();
        tansq *= tansq;
        let alpha = (nu2 - nu1).sin() * 0.33333 * ((4.0 + 3.0 * tansq).sqrt() - 1.0);
        if i == 0 {
            if let Some(sp) = startpoint {
                if sp != p1 {
                    let mut e = Element::new(
                        arc_color(color),
                        Kind::Polygon(Polygon {
                            style: arc.style,
                            width: arc.width,
                            points: vec![sp, p1],
                        }),
                    );
                    e.color = color;
                    path.parts.push(e);
                }
            }
        }
        let r = |v: f64| -> i16 { (v as f32).round() as i32 as i16 };
        let ctrl = [
            p1,
            Point::new(
                r(e1.x as f64 + alpha * ep1.x as f64),
                r(e1.y as f64 + alpha * ep1.y as f64),
            ),
            Point::new(
                r(e2.x as f64 - alpha * ep2.x as f64),
                r(e2.y as f64 - alpha * ep2.y as f64),
            ),
            Point::new(e2.x.round() as i32 as i16, e2.y.round() as i32 as i16),
        ];
        let mut sp = Spline {
            style: arc.style,
            width: arc.width,
            ctrl,
            points: [FPoint::default(); rxc_geom::INTSEGS],
        };
        sp.calc();
        path.parts.push(Element::new(color, Kind::Spline(sp)));
    }
}

fn arc_color(c: i32) -> i32 {
    c
}

/// Library page object for a load mode (created on first use).
fn libtop(doc: &mut Doc, mode: i32) -> ObjId {
    if mode == FONTLIB {
        if let Some(p) = doc.fontlib_page {
            return p;
        }
        let id = doc.add_object(Object::new("Font Character List"));
        doc.fontlib_page = Some(id);
        return id;
    }
    let li = (mode - LIBRARY).max(0) as usize;
    if let Some(p) = doc.libs.get(li).and_then(|l| l.page) {
        return p;
    }
    let name = doc.libs.get(li).map(|l| l.name.clone()).unwrap_or_default();
    let id = doc.add_object(Object::new(&name));
    if let Some(l) = doc.libs.get_mut(li) {
        l.page = Some(id);
    }
    id
}

/// `loadlibrary(mode)`: load a library (or font glyph) file. `name` is searched as
/// `libopen` does. Returns false if the file is missing or has no header.
pub fn loadlibrary(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    name: &str,
    mode: i32,
) -> bool {
    let path = env.find(name, ".lps").or_else(|| {
        if mode == FONTLIB {
            env.find(&format!("fonts/{name}"), ".lps")
        } else {
            None
        }
    });
    let Some(path) = path else {
        doc.msg("Library not found.");
        return false;
    };
    let data = match read_file(&path) {
        Ok(d) => d,
        Err(e) => {
            doc.msg(e);
            return false;
        }
    };
    let inname = path.to_string_lossy().to_string();
    let saveversion = doc.version.clone();
    doc.version = "1.9".into();
    let top = libtop(doc, mode);
    let mut rd = Reader::new(doc, env, eval, data, top);
    let mut nsptr: Option<String> = None;
    loop {
        let Some(temp) = rd.src.fgets(149) else {
            rd.msg("Error in library.");
            rd.doc.version = saveversion;
            return false;
        };
        // "%c %29s"
        let percentc = at(&temp, 0);
        let kw = word(&temp, 1, 29);
        if percentc == b'%' {
            if mode != FONTLIB && kw == "Library" {
                if let Some(c) = temp.iter().position(|&x| x == b':') {
                    let mut name = s(temp.get(c + 2..).unwrap_or(&[]));
                    if let Some(n) = name.find('\n') {
                        name.truncate(n);
                    }
                    let mut nm: &str = &name;
                    if nm == "(user)" {
                        nm = "";
                    }
                    nm = rxc_model::path::basename(nm);
                    let mut nm = nm.to_string();
                    if let Some(p) = nm.rfind('.') {
                        if &nm[p..] == ".lps" {
                            nm.truncate(p);
                        }
                    }
                    if let Some(i) = add_new_technology(rd.doc, Some(&nm), Some(&inname)) {
                        if let Some(t) = rd.doc.technologies.get_mut(i) {
                            t.flags &= !TECH_IMPORTED;
                            nsptr = Some(t.technology.clone());
                        }
                    }
                }
            } else if kw == "Version:" {
                if let Some(v) = scan_word(&temp, 1, 100)
                    .and_then(|(_, e)| scan_word(&temp, e, 19))
                    .map(|(w, _)| s(&w))
                {
                    rd.doc.version = v;
                }
            } else if kw == "XCircuitLib" {
                break;
            }
        }
    }
    let mut retstr = Vec::new();
    rd.objectread(top, 0, 0, mode, &mut retstr, DEFAULTCOLOR, nsptr.as_deref());
    cleanupaliases(rd.doc, mode);
    if mode != FONTLIB {
        rd.msg(format!("Loaded library file {inname}"));
    } else {
        rd.msg(format!("Loaded font file {inname}"));
    }
    rd.doc.version = if mode == FONTLIB {
        saveversion
    } else {
        PROG_VERSION.to_string()
    };
    true
}

/// `loadfile(mode 0)`: load a drawing into the current page (and following pages for a
/// multi-page file). `.lps` files are loaded as libraries into the user library.
pub fn loadfile(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    name: &str,
) -> Result<(), String> {
    // startloadfile: load, then show the first page loaded
    let firstpage = doc.page;
    let r = loadfile0(doc, env, eval, name);
    doc.page = firstpage;
    r
}

/// `loadfile(0, -1)` proper.
fn loadfile0(doc: &mut Doc, env: &Env, eval: &mut dyn ExprEval, name: &str) -> Result<(), String> {
    let path = env
        .find(name, ".ps")
        .ok_or_else(|| format!("Can't find file {name}"))?;
    let inname = path.to_string_lossy().to_string();
    if inname.ends_with(".lps") {
        let ul = LIBRARY + doc.userlib() as i32;
        loadlibrary(doc, env, eval, &inname, ul);
        return Ok(());
    }
    let data = read_file(&path)?;
    loadfile_data(doc, env, eval, &inname, data)
}

/// Load a drawing from memory (`inname` is recorded as the page file name).
pub fn loadfile_bytes(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    inname: &str,
    data: Vec<u8>,
) -> Result<(), String> {
    let firstpage = doc.page;
    let data = if data.len() > MAX_FILE {
        return Err("file too large".into());
    } else {
        data
    };
    let r = loadfile_data(doc, env, eval, inname, data);
    doc.page = firstpage;
    r
}

fn loadfile_data(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    inname: &str,
    data: Vec<u8>,
) -> Result<(), String> {
    let inname = inname.to_string();
    if data.is_empty() {
        return Err(format!(
            "Can't find file {inname}, won't overwrite current page"
        ));
    }
    let loclibnum = LIBRARY + doc.userlib() as i32;
    doc.version = "1.0".into();
    let mut multipage = 1i32;
    let mut pagesize = Point::new(612, 792);
    let mut temppmode: i16 = 0;
    let top0 = {
        doc.init_page(doc.page);
        doc.top().ok_or("no page")?
    };
    let mut rd = Reader::new(doc, env, eval, data, top0);
    let mut temp: Vec<u8>;
    let mut keyword: String;
    loop {
        let Some(t) = rd.src.fgets(149) else {
            return Err("Error: EOF in or before prolog.".into());
        };
        temp = t;
        let percentc = at(&temp, 0);
        keyword = word(&temp, 1, 29);
        if percentc == b'%' {
            if keyword == "XCircuit" {
                break;
            }
            if keyword == "XCircuitLib" {
                if compare_version(&rd.doc.version, "1.0") == 0 {
                    rd.doc.version = "1.9".into();
                }
                break;
            }
            if keyword == "%Page:" {
                break;
            }
            if keyword.contains("PS-Adobe") {
                temppmode = if contains(&temp, b"EPSF") { 0 } else { 1 };
            } else if keyword == "Version:" {
                if let Some(v) = scan_word(&temp, 1, 100)
                    .and_then(|(_, e)| scan_word(&temp, e, 20))
                    .map(|(w, _)| s(&w))
                {
                    rd.doc.version = v;
                }
            } else if keyword == "%Pages:" {
                let i = advance_token(&temp, 0);
                multipage = scan_int(&temp, i).map(|r| r.value).unwrap_or(0);
            } else if temppmode == 1 && keyword == "%BoundingBox:" {
                let i = advance_token(&temp, 0);
                let v = scan_numbers(temp.get(i..).unwrap_or(&[]), 4);
                if v.len() == 4 {
                    pagesize = Point::new(
                        (v[2] as i16).wrapping_add(v[0] as i16),
                        (v[3] as i16).wrapping_add(v[1] as i16),
                    );
                }
            }
        }
    }
    if keyword == "XCircuit" {
        rd.src.skiptocomment(&mut temp, 149);
    }
    let multipage = multipage.clamp(0, 10_000);
    let mut connlist: Vec<(usize, String)> = Vec::new();
    for page in 0..multipage {
        let mut pagestr = format!("{}", page + 1);
        if !contains(&temp, b"%%Page:") && !contains(&temp, b"offsets") {
            let top = rd.top;
            let mut ret = Vec::new();
            rd.objectread(top, 0, 0, loclibnum, &mut ret, DEFAULTCOLOR, None);
            temp = ret;
        }
        if contains(&temp, b"%%Page:") {
            pagestr = word(&temp, 8, 99);
            match rd.src.fgets(149) {
                Some(t) => temp = t,
                None => return Err("Error: bad page header.".into()),
            }
        }
        if page > 0 {
            // find the next undefined page
            let mut p = rd.doc.page;
            while p < rd.doc.pages.len()
                && rd.doc.pages.get(p).is_some_and(|x| x.pageinst.is_some())
            {
                p += 1;
            }
            rd.doc.page = p;
            rd.doc.init_page(p);
        }
        if contains(&temp, b"EndLib") {
            return Ok(());
        }
        // reset the page
        let pg = rd.doc.page;
        let top = rd.doc.top().ok_or("no page")?;
        rd.top = top;
        if let Some(o) = rd.doc.obj_mut(top) {
            let name = o.name.clone();
            *o = Object::new(&name);
        }
        let base = rd.doc.pages.first().cloned().unwrap_or_default();
        if let Some(p) = rd.doc.pages.get_mut(pg) {
            p.filename = None;
            p.background = Background::default();
            p.wirewidth = base.wirewidth;
            p.orient = base.orient;
            p.pmode = base.pmode;
            p.outscale = base.outscale;
            p.drawingscale = base.drawingscale;
            p.gridspace = base.gridspace;
            p.snapspace = base.snapspace;
            p.coordstyle = base.coordstyle;
            p.margins = base.margins;
            p.pagesize = if p.coordstyle == CM {
                Point::new(595, 842)
            } else {
                Point::new(612, 792)
            };
            p.pmode = temppmode;
            if temppmode == 1 {
                p.pagesize = pagesize;
            }
        }
        let (mut offx, mut offy) = (0i16, 0i16);
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 100_000 {
                return Err("Error: Problems encountered in page header.".into());
            }
            if contains(&temp, b"offsets") {
                let pc = at(&temp, 0);
                let x = scan_short(&temp, 1);
                let y = x.and_then(|x| scan_short(&temp, x.end));
                if pc != b'%' {
                    rd.msg("Something wrong in offsets line.");
                } else {
                    offx = x.map(|r| r.value).unwrap_or(0);
                    offy = y.map(|r| r.value).unwrap_or(0);
                }
            }
            if temppmode == 1 && contains(&temp, b"%%PageBoundingBox:") {
                let i = advance_token(&temp, 0);
                let v = scan_numbers(temp.get(i..).unwrap_or(&[]), 4);
                if let (Some(p), true) = (rd.doc.pages.get_mut(pg), v.len() == 4) {
                    p.pagesize = Point::new(v[2] as i16, v[3] as i16);
                }
            } else if contains(&temp, b"drawingscale") {
                let x = scan_short(&temp, 1);
                let y = x
                    .filter(|r| at(&temp, r.end) == b':')
                    .and_then(|r| scan_short(&temp, r.end + 1));
                if let (Some(p), Some(x), Some(y)) = (rd.doc.pages.get_mut(pg), x, y) {
                    p.drawingscale = Point::new(x.value, y.value);
                }
            } else if contains(&temp, b"hidden") {
                if let Some(o) = rd.doc.obj_mut(top) {
                    o.hidden = true;
                }
            } else if contains(&temp, b"is_symbol") {
                let name = word(&temp, 1, 49);
                checkschem(rd.doc, top, &name);
            } else if contains(&temp, b"is_primary") {
                let name = word(&temp, 1, 49);
                connlist.insert(0, (pg, name));
            } else if contains(&temp, b"gridspace") {
                let a = scan_float(&temp, 1);
                let b = a.and_then(|a| scan_float(&temp, a.end));
                if let (Some(p), Some(a), Some(b)) = (rd.doc.pages.get_mut(pg), a, b) {
                    p.gridspace = a.value;
                    p.snapspace = b.value;
                }
            } else if contains(&temp, b"scale") || contains(&temp, b"rotate") {
                let f = scan_float(&temp, 0);
                let tmpfl = f.map(|r| r.value).unwrap_or(0.0);
                let teststr = f.map(|r| word(&temp, r.end, 49)).unwrap_or_default();
                if teststr.contains("scale") {
                    if let Some(p) = rd.doc.pages.get_mut(pg) {
                        // "xcircuit::coordstyle inches" is not a valid option (no change)
                        if !teststr.contains("inch") {
                            p.coordstyle = CM;
                        }
                        p.outscale = tmpfl;
                    }
                } else if teststr == "rotate" {
                    if let Some(p) = rd.doc.pages.get_mut(pg) {
                        p.orient = tmpfl as i16;
                    }
                    let t2 = rd.src.fgets(149).unwrap_or_default();
                    temp = t2;
                    let f2 = scan_float(&temp, 0);
                    let tmp2 = f2.map(|r| r.value).unwrap_or(0.0);
                    let ts2 = f2.map(|r| word(&temp, r.end, 19)).unwrap_or_default();
                    if ts2.contains("scale") {
                        if let Some(p) = rd.doc.pages.get_mut(pg) {
                            if !ts2.contains("inch") {
                                p.coordstyle = CM;
                            }
                            p.outscale = tmp2;
                        }
                    } else {
                        let third = scan_float(&temp, 0)
                            .and_then(|r| scan_float(&temp, r.end))
                            .map(|r| word(&temp, r.end, 19))
                            .unwrap_or_default();
                        if third == "scale" {
                            let ps = getpsscale(rd.doc, 1.0, pg);
                            if let Some(p) = rd.doc.pages.get_mut(pg) {
                                p.outscale = tmp2 / ps;
                            }
                        } else {
                            return Err("Error in scale/rotate constructs.".into());
                        }
                    }
                } else {
                    let third = f
                        .and_then(|r| scan_word(&temp, r.end, 49))
                        .map(|(_, e)| word(&temp, e, 19))
                        .unwrap_or_default();
                    if third == "scale" {
                        let ps = getpsscale(rd.doc, 1.0, pg);
                        if let Some(p) = rd.doc.pages.get_mut(pg) {
                            p.outscale = tmpfl / ps;
                        }
                    } else {
                        return Err("Error in scale/rotate constructs.".into());
                    }
                }
            } else if contains(&temp, b"setlinewidth") {
                let w = scan_float(&temp, 0).map(|r| r.value).unwrap_or(2.6);
                if let Some(p) = rd.doc.pages.get_mut(pg) {
                    p.wirewidth = (w as f64 / 1.3) as f32; // C: float /= 1.3 (double)
                }
                break;
            } else if contains(&temp, b"insertion") {
                rd.msg("Warning:  background PostScript insertion not supported; skipped.");
                let mut g = 0;
                while let Some(l) = rd.src.fgets(149) {
                    g += 1;
                    if contains(&l, b"end_insert") || g > 1_000_000 {
                        break;
                    }
                }
            } else if contains(&temp, b"<<") {
                let mut b = temp.clone();
                let mut g = 0;
                while !contains(&b, b">>") && g < 10_000 {
                    g += 1;
                    if let Some(n) = b.iter().position(|&c| c == b'\n') {
                        b.truncate(n);
                    }
                    b.push(b' ');
                    match rd.src.fgets(149) {
                        Some(l) => b.extend_from_slice(&l),
                        None => break,
                    }
                }
                let mut dummy = Vec::new();
                rd.readparams(None, None, &mut dummy, top, &b);
            }
            match rd.src.fgets(149) {
                Some(t) => temp = t,
                None => return Err("Error: Problems encountered in page header.".into()),
            }
        }
        let mut ret = Vec::new();
        rd.objectread(top, offx, offy, LIBRARY, &mut ret, DEFAULTCOLOR, None);
        temp = ret;
        if contains(&temp, b"showpage") && multipage != 1 {
            rd.src.skiptocomment(&mut temp, 149);
        }
        // filename and page name
        let root = rxc_model::path::basename(&inname).to_string();
        if let Some(p) = rd.doc.pages.get_mut(pg) {
            p.filename = Some(inname.clone());
        }
        let tpstr = format!("{}", page + 1);
        let newname = if pagestr == tpstr {
            let mut n: String = root.chars().take(79).collect();
            if let Some(d) = n.rfind('.') {
                let ext = &n[d + 1..];
                if ext == "ps" || ext == "eps" {
                    n.truncate(d);
                }
            }
            n
        } else {
            pagestr.chars().take(79).collect()
        };
        if let Some(o) = rd.doc.obj_mut(top) {
            o.name = newname;
        }
        rxc_text::bbox::calcbbox_page(rd.doc, pg, rd.eval);
    }
    if !temp.starts_with(b"%%Trailer") {
        let top = rd.top;
        let mut ret = Vec::new();
        rd.objectread(top, 0, 0, loclibnum, &mut ret, DEFAULTCOLOR, None);
    }
    cleanupaliases(rd.doc, loclibnum);
    for (pg, master) in connlist {
        let m = rd
            .doc
            .pages
            .iter()
            .filter_map(|p| p.object())
            .find(|&o| rd.doc.name(o) == master);
        match m {
            Some(m) => {
                if let Some(po) = rd.doc.pages.get(pg).and_then(|p| p.object()) {
                    if let Some(o) = rd.doc.obj_mut(po) {
                        o.symschem = Some(m);
                        o.schemtype = SECONDARY;
                    }
                }
            }
            None => rd.msg(format!(
                "Error:  Cannot find primary schematic for page {}",
                pg + 1
            )),
        }
    }
    let n = multipage;
    rd.msg(format!(
        "Loaded file: {inname} ({n} page{})",
        if n > 1 { "s" } else { "" }
    ));
    rd.doc.version = PROG_VERSION.to_string();
    Ok(())
}

/// `getpsscale`
pub fn getpsscale(doc: &Doc, value: f32, page: usize) -> f32 {
    let cs = doc.pages.get(page).map(|p| p.coordstyle).unwrap_or(0);
    if cs != CM {
        value * INCHSCALE
    } else {
        value * CMSCALE
    }
}

/// `checkschem`: link a page to the library symbol of the same name.
pub fn checkschem(doc: &mut Doc, page: ObjId, cname: &str) -> bool {
    if doc.obj(page).is_some_and(|o| o.symschem.is_some()) {
        return false;
    }
    let all: Vec<ObjId> = doc.libs.iter().flat_map(|l| l.objects.clone()).collect();
    for t in all {
        if compare_qualified(cname, doc.name(t)) {
            if let Some(o) = doc.obj_mut(page) {
                o.symschem = Some(t);
                o.schemtype = PRIMARY;
            }
            if let Some(o) = doc.obj_mut(t) {
                o.symschem = Some(page);
                o.schemtype = SYMBOL;
            }
            return true;
        }
    }
    false
}

/// `xcircuit::library load <file>`: `loadlibrary`, falling back to `loadfile` in library
/// mode, which for an existing ".lps" file calls `loadlibrary` again and reports success.
pub fn library_load_command(
    doc: &mut Doc,
    env: &Env,
    eval: &mut dyn ExprEval,
    name: &str,
    mode: i32,
) -> bool {
    if loadlibrary(doc, env, eval, name, mode) {
        return true;
    }
    // Ported from xcircuit src/files.c (loadfile): the fallback succeeds only if the file
    // exists, as given (".lps" names) or with ".lps" appended.
    let found = match env.find(name, ".ps") {
        Some(_) => name.ends_with(".lps"),
        None => env.find(name, ".lps").is_some(),
    };
    if found {
        loadlibrary(doc, env, eval, name, mode);
        return true;
    }
    false
}
