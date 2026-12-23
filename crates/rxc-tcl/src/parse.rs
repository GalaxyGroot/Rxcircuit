// SPDX-License-Identifier: MIT
//! The Dodekalogue: parsing scripts into commands, words and substitution parts.

use crate::TclError;
use std::rc::Rc;

/// Maximum nesting of `[...]` while parsing.
const MAX_PARSE_DEPTH: usize = 400;

#[derive(Debug)]
pub struct Script {
    pub src: String,
    pub cmds: Vec<Command>,
}

#[derive(Debug)]
pub struct Command {
    pub words: Vec<Word>,
    /// 1-based line of the command within its script.
    pub line: usize,
    /// byte range of the command text within the script source
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub struct Word {
    pub expand: bool,
    pub parts: Vec<Part>,
}

#[derive(Debug)]
pub enum Part {
    Lit(String),
    Var(String, Option<Vec<Part>>),
    Cmd(Rc<Script>),
}

impl Script {
    pub fn cmd_text(&self, c: &Command) -> &str {
        self.src.get(c.start..c.end).unwrap_or("")
    }
}

fn perr(msg: &str) -> TclError {
    TclError::with_code(msg, format!("TCL PARSE {}", parse_code(msg)))
}

fn parse_code(msg: &str) -> &'static str {
    if msg.contains("brace") {
        "BRACE"
    } else if msg.contains("bracket") {
        "BRACKET"
    } else if msg.contains("quote") || msg.contains('"') {
        "QUOTE"
    } else {
        "VARNAME"
    }
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c)
}

/// Is this a backslash-newline at `i`?
fn bs_nl(b: &[u8], i: usize) -> bool {
    b.get(i) == Some(&b'\\') && b.get(i + 1) == Some(&b'\n')
}

/// Skip a backslash-newline and the white space after it; returns the new index.
fn skip_bs_nl(b: &[u8], mut i: usize) -> usize {
    i += 2;
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    i
}

/// Decode one backslash sequence starting at `b[i] == '\\'`. Returns the text and the
/// index after the sequence.
pub fn backslash(b: &[u8], i: usize) -> (String, usize) {
    let n = b.len();
    let j = i + 1;
    if j >= n {
        return ("\\".into(), n);
    }
    let hex_val = |start: usize, max: usize| -> (u32, usize) {
        let mut v: u32 = 0;
        let mut k = start;
        while k < n && k - start < max && (b[k] as char).is_ascii_hexdigit() {
            v = v * 16 + (b[k] as char).to_digit(16).unwrap_or(0);
            k += 1;
        }
        (v, k)
    };
    let ch = |c: u32| char::from_u32(c).unwrap_or('\u{fffd}').to_string();
    match b[j] {
        b'a' => ("\u{7}".into(), j + 1),
        b'b' => ("\u{8}".into(), j + 1),
        b'f' => ("\u{c}".into(), j + 1),
        b'n' => ("\n".into(), j + 1),
        b'r' => ("\r".into(), j + 1),
        b't' => ("\t".into(), j + 1),
        b'v' => ("\u{b}".into(), j + 1),
        b'\n' => (" ".into(), skip_bs_nl(b, i)),
        b'x' => {
            let (v, k) = hex_val(j + 1, 2);
            if k == j + 1 {
                ("x".into(), j + 1)
            } else {
                (ch(v), k)
            }
        }
        b'u' => {
            let (v, k) = hex_val(j + 1, 4);
            if k == j + 1 {
                ("u".into(), j + 1)
            } else {
                (ch(v), k)
            }
        }
        b'U' => {
            let (v, k) = hex_val(j + 1, 8);
            if k == j + 1 {
                ("U".into(), j + 1)
            } else if v > 0x10ffff {
                // Tcl takes only as many digits as give a valid code point
                let (v2, k2) = hex_val(j + 1, 6);
                (ch(v2.min(0x10ffff)), k2)
            } else {
                (ch(v), k)
            }
        }
        b'0'..=b'7' => {
            let mut v: u32 = 0;
            let mut k = j;
            while k < n && k - j < 3 && (b'0'..=b'7').contains(&b[k]) {
                v = v * 8 + u32::from(b[k] - b'0');
                k += 1;
            }
            (ch(v & 0xff), k)
        }
        c if c < 0x80 => ((c as char).to_string(), j + 1),
        _ => {
            // a multi-byte UTF-8 character: copy it whole
            let mut k = j + 1;
            while k < n && (b[k] & 0xc0) == 0x80 {
                k += 1;
            }
            (String::from_utf8_lossy(&b[j..k]).into_owned(), k)
        }
    }
}

pub fn is_varname_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub struct Parser<'a> {
    b: &'a [u8],
    src: &'a str,
    depth: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// bare word; `nested` means `]` ends the command
    Bare(bool),
    Quoted,
    /// inside `$a(...)`
    Index,
}

/// Parse a complete script.
pub fn parse_script(src: &str) -> Result<Script, TclError> {
    let mut p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    let (cmds, _) = p.script(0, false)?;
    Ok(Script {
        src: src.to_string(),
        cmds,
    })
}

/// Parse a string for `subst` (all of it is one quoted-like word without terminators).
pub fn parse_subst(src: &str, bs: bool, vars: bool, cmds: bool) -> Result<Vec<Part>, TclError> {
    let mut p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    p.subst_parts(bs, vars, cmds)
}

/// Parse a variable reference `$...` at `b[i] == '$'` inside `src` (used by expr).
/// Returns the part (or None if `$` is literal) and the next index.
pub fn parse_var_at(src: &str, i: usize) -> Result<(Option<Part>, usize), TclError> {
    let mut p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    p.var(i)
}

/// Parse a bracketed command `[...]` at `b[i] == '['` (used by expr).
pub fn parse_cmd_at(src: &str, i: usize) -> Result<(Part, usize), TclError> {
    let mut p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    let (cmds, end) = p.script(i + 1, true)?;
    let inner = src
        .get(i + 1..end.saturating_sub(1))
        .unwrap_or("")
        .to_string();
    Ok((
        Part::Cmd(Rc::new(Script {
            src: inner,
            cmds: shift(cmds, i + 1),
        })),
        end,
    ))
}

/// Parse a quoted string's parts; `i` is the index after the opening quote.
pub fn parse_quoted_at(src: &str, i: usize) -> Result<(Vec<Part>, usize), TclError> {
    let mut p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    p.parts(i, Mode::Quoted)
}

/// Parse a braced string at `src[i] == '{'`.
pub fn parse_braced_at(src: &str, i: usize) -> Result<(String, usize), TclError> {
    let p = Parser {
        b: src.as_bytes(),
        src,
        depth: 0,
    };
    p.braced(i)
}

/// Make command offsets relative to the start of a nested script.
fn shift(mut cmds: Vec<Command>, base: usize) -> Vec<Command> {
    for c in &mut cmds {
        c.start = c.start.saturating_sub(base);
        c.end = c.end.saturating_sub(base);
    }
    cmds
}

impl<'a> Parser<'a> {
    fn text(&self, a: usize, z: usize) -> String {
        String::from_utf8_lossy(self.b.get(a..z).unwrap_or(&[])).into_owned()
    }

    /// Parse commands from `i`. In nested mode stops after the matching `]` and returns
    /// the index after it.
    fn script(&mut self, mut i: usize, nested: bool) -> Result<(Vec<Command>, usize), TclError> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH || crate::interp::stack_exceeded() {
            return Err(perr("too many nested brackets"));
        }
        let b = self.b;
        let n = b.len();
        let mut cmds = Vec::new();
        let mut line = 1usize;
        let mut line_pos = i;
        loop {
            // skip white space, newlines and semicolons between commands
            loop {
                if i < n && (is_ws(b[i]) || b[i] == b'\n' || b[i] == b';') {
                    i += 1;
                } else if bs_nl(b, i) {
                    i = skip_bs_nl(b, i);
                } else {
                    break;
                }
            }
            if i >= n {
                if nested {
                    return Err(perr("missing close-bracket"));
                }
                break;
            }
            if nested && b[i] == b']' {
                self.depth -= 1;
                return Ok((cmds, i + 1));
            }
            if b[i] == b'#' {
                while i < n && b[i] != b'\n' {
                    if b[i] == b'\\' && i + 1 < n {
                        i += 1;
                    }
                    i += 1;
                }
                continue;
            }
            // line number of this command
            line += b
                .get(line_pos..i)
                .map(|s| s.iter().filter(|&&c| c == b'\n').count())
                .unwrap_or(0);
            line_pos = i;
            let start = i;
            let mut words = Vec::new();
            loop {
                // skip separators inside the command
                loop {
                    if i < n && is_ws(b[i]) {
                        i += 1;
                    } else if bs_nl(b, i) {
                        i = skip_bs_nl(b, i);
                    } else {
                        break;
                    }
                }
                if i >= n || b[i] == b'\n' || b[i] == b';' || (nested && b[i] == b']') {
                    break;
                }
                let (w, ni) = self.word(i, nested)?;
                words.push(w);
                i = ni;
            }
            let end = i;
            cmds.push(Command {
                words,
                line,
                start,
                end,
            });
        }
        self.depth -= 1;
        Ok((cmds, i))
    }

    fn word(&mut self, mut i: usize, nested: bool) -> Result<(Word, usize), TclError> {
        let b = self.b;
        let n = b.len();
        let mut expand = false;
        if b.get(i..i + 3) == Some(b"{*}".as_slice()) {
            if let Some(&c) = b.get(i + 3) {
                if !is_ws(c) && c != b'\n' && c != b';' && !(nested && c == b']') {
                    expand = true;
                    i += 3;
                }
            }
        }
        let ends_word = |c: u8| is_ws(c) || c == b'\n' || c == b';' || (nested && c == b']');
        if i < n && b[i] == b'{' {
            let (txt, ni) = self.braced(i)?;
            if ni < n && !ends_word(b[ni]) && !bs_nl(b, ni) {
                return Err(perr("extra characters after close-brace"));
            }
            return Ok((
                Word {
                    expand,
                    parts: vec![Part::Lit(txt)],
                },
                ni,
            ));
        }
        if i < n && b[i] == b'"' {
            let (parts, ni) = self.parts(i + 1, Mode::Quoted)?;
            if ni < n && !ends_word(b[ni]) && !bs_nl(b, ni) {
                return Err(perr("extra characters after close-quote"));
            }
            return Ok((Word { expand, parts }, ni));
        }
        let (parts, ni) = self.parts(i, Mode::Bare(nested))?;
        Ok((Word { expand, parts }, ni))
    }

    /// A braced string at `b[i] == '{'`: returns the content and the index after `}`.
    fn braced(&self, i: usize) -> Result<(String, usize), TclError> {
        let b = self.b;
        let n = b.len();
        let mut depth = 1;
        let mut j = i + 1;
        let mut out: Vec<u8> = Vec::new();
        while j < n {
            match b[j] {
                b'\\' => {
                    if bs_nl(b, j) {
                        out.push(b' ');
                        j = skip_bs_nl(b, j);
                        continue;
                    }
                    out.push(b'\\');
                    if j + 1 < n {
                        out.push(b[j + 1]);
                    }
                    j += 2;
                    continue;
                }
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((String::from_utf8_lossy(&out).into_owned(), j + 1));
                    }
                }
                _ => {}
            }
            out.push(b[j]);
            j += 1;
        }
        Err(perr("missing close-brace"))
    }

    fn subst_parts(&mut self, bs: bool, vars: bool, cmds: bool) -> Result<Vec<Part>, TclError> {
        let b = self.b;
        let n = b.len();
        let mut parts = Vec::new();
        let mut lit: Vec<u8> = Vec::new();
        let mut i = 0;
        while i < n {
            match b[i] {
                b'\\' if bs => {
                    let (t, ni) = backslash(b, i);
                    lit.extend_from_slice(t.as_bytes());
                    i = ni;
                }
                b'$' if vars => {
                    let (p, ni) = self.var(i)?;
                    match p {
                        Some(p) => {
                            flush(&mut lit, &mut parts);
                            parts.push(p);
                        }
                        None => lit.push(b'$'),
                    }
                    i = ni;
                }
                b'[' if cmds => {
                    flush(&mut lit, &mut parts);
                    let (c, ni) = self.script(i + 1, true)?;
                    let inner = self.text(i + 1, ni.saturating_sub(1));
                    parts.push(Part::Cmd(Rc::new(Script {
                        src: inner,
                        cmds: shift(c, i + 1),
                    })));
                    i = ni;
                }
                c => {
                    lit.push(c);
                    i += 1;
                }
            }
        }
        flush(&mut lit, &mut parts);
        Ok(parts)
    }

    fn parts(&mut self, mut i: usize, mode: Mode) -> Result<(Vec<Part>, usize), TclError> {
        let b = self.b;
        let n = b.len();
        let mut parts = Vec::new();
        let mut lit: Vec<u8> = Vec::new();
        loop {
            if i >= n {
                match mode {
                    Mode::Quoted => return Err(perr("missing \"")),
                    Mode::Index => return Err(perr("missing )")),
                    _ => break,
                }
            }
            let c = b[i];
            match mode {
                Mode::Bare(nested) => {
                    if is_ws(c) || c == b'\n' || c == b';' || (nested && c == b']') || bs_nl(b, i) {
                        break;
                    }
                }
                Mode::Quoted => {
                    if c == b'"' {
                        i += 1;
                        break;
                    }
                }
                Mode::Index => {
                    if c == b')' {
                        i += 1;
                        break;
                    }
                }
            }
            match c {
                b'\\' => {
                    let (t, ni) = backslash(b, i);
                    lit.extend_from_slice(t.as_bytes());
                    i = ni;
                }
                b'$' => {
                    let (p, ni) = self.var(i)?;
                    match p {
                        Some(p) => {
                            flush(&mut lit, &mut parts);
                            parts.push(p);
                        }
                        None => lit.push(b'$'),
                    }
                    i = ni;
                }
                b'[' => {
                    flush(&mut lit, &mut parts);
                    let (c, ni) = self.script(i + 1, true)?;
                    let inner = self.text(i + 1, ni.saturating_sub(1));
                    parts.push(Part::Cmd(Rc::new(Script {
                        src: inner,
                        cmds: shift(c, i + 1),
                    })));
                    i = ni;
                }
                _ => {
                    lit.push(c);
                    i += 1;
                }
            }
        }
        flush(&mut lit, &mut parts);
        Ok((parts, i))
    }

    /// `$` at `i`. Returns None for a literal `$`.
    fn var(&mut self, i: usize) -> Result<(Option<Part>, usize), TclError> {
        let b = self.b;
        let n = b.len();
        let mut j = i + 1;
        if j < n && b[j] == b'{' {
            let start = j + 1;
            let mut k = start;
            while k < n && b[k] != b'}' {
                k += 1;
            }
            if k >= n {
                return Err(perr("missing close-brace for variable name"));
            }
            return Ok((Some(Part::Var(self.text(start, k), None)), k + 1));
        }
        let start = j;
        loop {
            if j < n && is_varname_char(b[j]) {
                j += 1;
            } else if j + 1 < n && b[j] == b':' && b[j + 1] == b':' {
                j += 2;
                while j < n && b[j] == b':' {
                    j += 1;
                }
            } else {
                break;
            }
        }
        let name = self.text(start, j);
        if j < n && b[j] == b'(' {
            let (idx, nj) = self.parts(j + 1, Mode::Index)?;
            return Ok((Some(Part::Var(name, Some(idx))), nj));
        }
        if name.is_empty() {
            return Ok((None, i + 1));
        }
        let _ = self.src;
        Ok((Some(Part::Var(name, None)), j))
    }
}

fn flush(lit: &mut Vec<u8>, parts: &mut Vec<Part>) {
    if !lit.is_empty() {
        parts.push(Part::Lit(String::from_utf8_lossy(lit).into_owned()));
        lit.clear();
    }
}

/// `info complete`: is the script syntactically complete?
pub fn is_complete(src: &str) -> bool {
    match parse_script(src) {
        Ok(_) => true,
        Err(e) => {
            let m = e.message();
            !(m.starts_with("missing") || m.contains("missing close"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        let s = parse_script("set a {b c} \"d $e\" [f g]; # c\nx\\\n y").ok();
        let s = s.as_ref();
        assert_eq!(s.map(|s| s.cmds.len()), Some(2));
        assert_eq!(s.map(|s| s.cmds[0].words.len()), Some(5));
        assert_eq!(s.map(|s| s.cmds[1].words.len()), Some(2));
        assert_eq!(s.map(|s| s.cmds[1].line), Some(2));
    }

    #[test]
    fn errors() {
        assert!(parse_script("set a {b").is_err());
        assert!(parse_script("set a \"b").is_err());
        assert!(parse_script("set a [b").is_err());
        assert!(parse_script("set a {b}c").is_err());
    }
}
