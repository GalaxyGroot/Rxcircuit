// SPDX-License-Identifier: MIT
//! `expr`: parsing to a tree and lazy evaluation with Tcl semantics.

use crate::interp::Interp;
use crate::parse::{parse_braced_at, parse_cmd_at, parse_quoted_at, parse_var_at, Part};
use crate::value::{bad_octal, fmt_double, parse_bool, parse_double, parse_num, Num};
use crate::{TclError, TclResult};
use std::rc::Rc;

const MAX_EXPR_DEPTH: usize = 300;

#[derive(Debug)]
pub enum Node {
    Num(Num),
    Str(String),
    Parts(Vec<Part>),
    Sub(Part),
    Unary(&'static str, Box<Node>),
    Bin(&'static str, Box<Node>, Box<Node>),
    Tern(Box<Node>, Box<Node>, Box<Node>),
    Func(String, Vec<Node>),
}

#[derive(Debug)]
enum Tok {
    Operand(Node),
    Op(&'static str),
    LParen,
    RParen,
    Comma,
    Func(String),
}

/// A value during evaluation.
#[derive(Debug, Clone)]
enum V {
    I(i64),
    D(f64),
    S(String),
}

impl V {
    fn to_str(&self) -> String {
        match self {
            V::I(i) => i.to_string(),
            V::D(d) => fmt_double(*d),
            V::S(s) => s.clone(),
        }
    }
    fn num(&self) -> Option<Num> {
        match self {
            V::I(i) => Some(Num::Int(*i)),
            V::D(d) => Some(Num::Dbl(*d)),
            V::S(s) => parse_num(s),
        }
    }
}

fn syntax(msg: &str, src: &str, pos: usize) -> TclError {
    let pre = src.get(..pos).unwrap_or(src);
    let post = src.get(pos..).unwrap_or("");
    TclError::with_code(
        format!("{msg} at _@_\nin expression \"{pre}_@_{post}\""),
        "TCL PARSE EXPR",
    )
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, TclError> {
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0;
    let mut out = Vec::new();
    while i < n {
        let c = b[i];
        if matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            i += 1;
            continue;
        }
        if c == b'\\' && b.get(i + 1) == Some(&b'\n') {
            i += 2;
            continue;
        }
        let start = i;
        if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let mut j = i;
            let hexish = b
                .get(i + 1)
                .is_some_and(|x| matches!(x, b'x' | b'X' | b'b' | b'B' | b'o' | b'O'))
                && c == b'0';
            while j < n {
                let d = b[j];
                let exp_sign = (d == b'+' || d == b'-')
                    && !hexish
                    && j > i
                    && matches!(b[j - 1], b'e' | b'E')
                    && b.get(j + 1).is_some_and(|x| x.is_ascii_digit());
                if d.is_ascii_alphanumeric() || d == b'.' || exp_sign {
                    j += 1;
                } else {
                    break;
                }
            }
            let txt = src.get(i..j).unwrap_or("");
            let parsed = if txt == "9223372036854775808" {
                Some(Num::Int(i64::MIN))
            } else {
                parse_num(txt)
            };
            match parsed {
                Some(v) => out.push((Tok::Operand(Node::Num(v)), start)),
                None => {
                    // maybe a number followed by junk: take the longest numeric prefix
                    let mut k = j;
                    while k > i && parse_num(src.get(i..k).unwrap_or("")).is_none() {
                        k -= 1;
                    }
                    if k == i || bad_octal(src.get(i..j).unwrap_or("")) {
                        let mut e = syntax("missing operator", src, i + 1);
                        if let TclError::Error { msg, .. } = &mut e {
                            msg.push_str(";\nlooks like invalid octal number");
                        }
                        return Err(e);
                    }
                    let v = parse_num(src.get(i..k).unwrap_or("")).unwrap_or(Num::Int(0));
                    out.push((Tok::Operand(Node::Num(v)), start));
                    j = k;
                }
            }
            i = j;
            continue;
        }
        match c {
            b'$' => {
                let (p, j) = parse_var_at(src, i)?;
                match p {
                    Some(p) => out.push((Tok::Operand(Node::Sub(p)), start)),
                    None => {
                        return Err(TclError::with_code(
                            format!("invalid character \"$\"\nin expression \"{src}\""),
                            "TCL PARSE EXPR",
                        ))
                    }
                }
                i = j;
            }
            b'[' => {
                let (p, j) = parse_cmd_at(src, i)?;
                out.push((Tok::Operand(Node::Sub(p)), start));
                i = j;
            }
            b'"' => {
                let (parts, j) = parse_quoted_at(src, i + 1)?;
                let node = match parts.as_slice() {
                    [] => Node::Str(String::new()),
                    [Part::Lit(s)] => Node::Str(s.clone()),
                    _ => Node::Parts(parts),
                };
                out.push((Tok::Operand(node), start));
                i = j;
            }
            b'{' => {
                let (s, j) = parse_braced_at(src, i)?;
                out.push((Tok::Operand(Node::Str(s)), start));
                i = j;
            }
            b'(' => {
                out.push((Tok::LParen, start));
                i += 1;
            }
            b')' => {
                out.push((Tok::RParen, start));
                i += 1;
            }
            b',' => {
                out.push((Tok::Comma, start));
                i += 1;
            }
            _ if matches!(src.get(i..i + 2), Some("eq" | "ne" | "in" | "ni"))
                && !b
                    .get(i + 2)
                    .is_some_and(|x| x.is_ascii_alphabetic() || *x >= 0x80) =>
            {
                let op: &'static str = match src.get(i..i + 2) {
                    Some("eq") => "eq",
                    Some("ne") => "ne",
                    Some("in") => "in",
                    _ => "ni",
                };
                out.push((Tok::Op(op), start));
                i += 2;
            }
            _ if c.is_ascii_alphabetic()
                || c == b'_'
                || (c == b':' && b.get(i + 1) == Some(&b':')) =>
            {
                let mut j = i;
                loop {
                    if j < n && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                        j += 1;
                    } else if j + 1 < n && b[j] == b':' && b[j + 1] == b':' {
                        j += 2;
                    } else {
                        break;
                    }
                }
                let word = src.get(i..j).unwrap_or("");
                let mut k = j;
                while k < n && matches!(b[k], b' ' | b'\t' | b'\n' | b'\r') {
                    k += 1;
                }
                if k < n && b[k] == b'(' {
                    out.push((Tok::Func(word.to_string()), start));
                    i = k + 1;
                    continue;
                }
                let op = match word {
                    "eq" => Some("eq"),
                    "ne" => Some("ne"),
                    "in" => Some("in"),
                    "ni" => Some("ni"),
                    _ => None,
                };
                if let Some(op) = op {
                    out.push((Tok::Op(op), start));
                } else if let Some(d) = parse_double(word) {
                    out.push((Tok::Operand(Node::Num(Num::Dbl(d))), start));
                } else if parse_bool(word).is_some() {
                    out.push((Tok::Operand(Node::Str(word.to_string())), start));
                } else {
                    return Err(TclError::with_code(
                        format!(
                            "invalid bareword \"{word}\"\nin expression \"{src}\";\nshould be \"${word}\" or \"{{{word}}}\" or \"{word}(...)\" or ..."
                        ),
                        "TCL PARSE EXPR BAREWORD",
                    ));
                }
                i = j;
            }
            _ => {
                let two = src.get(i..i + 2).unwrap_or("");
                let op: Option<&'static str> = match two {
                    "**" => Some("**"),
                    "<<" => Some("<<"),
                    ">>" => Some(">>"),
                    "<=" => Some("<="),
                    ">=" => Some(">="),
                    "==" => Some("=="),
                    "!=" => Some("!="),
                    "&&" => Some("&&"),
                    "||" => Some("||"),
                    _ => None,
                };
                if let Some(op) = op {
                    out.push((Tok::Op(op), start));
                    i += 2;
                    continue;
                }
                let op: Option<&'static str> = match c {
                    b'*' => Some("*"),
                    b'/' => Some("/"),
                    b'%' => Some("%"),
                    b'+' => Some("+"),
                    b'-' => Some("-"),
                    b'<' => Some("<"),
                    b'>' => Some(">"),
                    b'&' => Some("&"),
                    b'|' => Some("|"),
                    b'^' => Some("^"),
                    b'~' => Some("~"),
                    b'!' => Some("!"),
                    b'?' => Some("?"),
                    b':' => Some(":"),
                    _ => None,
                };
                match op {
                    Some(op) => {
                        out.push((Tok::Op(op), start));
                        i += 1;
                    }
                    None => {
                        let ch: String = src.get(i..).unwrap_or("").chars().take(1).collect();
                        return Err(TclError::with_code(
                            format!("invalid character \"{ch}\"\nin expression \"{src}\""),
                            "TCL PARSE EXPR",
                        ));
                    }
                }
            }
        }
    }
    Ok(out)
}

struct P<'a> {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    src: &'a str,
    depth: usize,
}

fn prec(op: &str) -> Option<u8> {
    Some(match op {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "in" | "ni" => 6,
        "eq" | "ne" => 7,
        "==" | "!=" => 8,
        "<" | ">" | "<=" | ">=" => 9,
        "<<" | ">>" => 10,
        "+" | "-" => 11,
        "*" | "/" | "%" => 12,
        "**" => 13,
        _ => return None,
    })
}

impl<'a> P<'a> {
    fn here(&self) -> usize {
        self.toks
            .get(self.pos)
            .map(|t| t.1)
            .unwrap_or(self.src.len())
    }

    fn peek_op(&self) -> Option<&'static str> {
        match self.toks.get(self.pos) {
            Some((Tok::Op(o), _)) => Some(o),
            _ => None,
        }
    }

    fn ternary(&mut self) -> Result<Node, TclError> {
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH || crate::interp::stack_exceeded() {
            return Err(TclError::msg("expression nested too deeply"));
        }
        let cond = self.binary(1)?;
        let r = if self.peek_op() == Some("?") {
            self.pos += 1;
            let a = self.ternary()?;
            if self.peek_op() != Some(":") {
                return Err(syntax("missing operator \":\"", self.src, self.here()));
            }
            self.pos += 1;
            let b = self.ternary()?;
            Node::Tern(Box::new(cond), Box::new(a), Box::new(b))
        } else {
            cond
        };
        self.depth -= 1;
        Ok(r)
    }

    fn binary(&mut self, min: u8) -> Result<Node, TclError> {
        let mut lhs = self.unary()?;
        while let Some(op) = self.peek_op() {
            let Some(p) = prec(op) else { break };
            if p < min {
                break;
            }
            self.pos += 1;
            let rhs = if op == "**" {
                self.binary(p)?
            } else {
                self.binary(p + 1)?
            };
            lhs = Node::Bin(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Node, TclError> {
        if let Some(op @ ("-" | "+" | "~" | "!")) = self.peek_op() {
            self.depth += 1;
            if self.depth > MAX_EXPR_DEPTH || crate::interp::stack_exceeded() {
                return Err(TclError::msg("expression nested too deeply"));
            }
            self.pos += 1;
            let e = self.unary()?;
            self.depth -= 1;
            return Ok(Node::Unary(op, Box::new(e)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Node, TclError> {
        let here = self.here();
        let Some((tok, _)) = self.toks.get_mut(self.pos) else {
            return Err(syntax("missing operand", self.src, here));
        };
        match tok {
            Tok::Operand(_) => {
                let t = std::mem::replace(tok, Tok::Comma);
                self.pos += 1;
                match t {
                    Tok::Operand(n) => Ok(n),
                    _ => Err(TclError::msg("internal expr error")),
                }
            }
            Tok::LParen => {
                self.pos += 1;
                let e = self.ternary()?;
                match self.toks.get(self.pos) {
                    Some((Tok::RParen, _)) => {
                        self.pos += 1;
                        Ok(e)
                    }
                    None => Err(TclError::with_code(
                        format!("unbalanced open paren\nin expression \"{}\"", self.src),
                        "TCL PARSE EXPR",
                    )),
                    _ => Err(syntax("missing close parenthesis", self.src, self.here())),
                }
            }
            Tok::Func(name) => {
                let name = name.clone();
                self.pos += 1;
                let mut args = Vec::new();
                if matches!(self.toks.get(self.pos), Some((Tok::RParen, _))) {
                    self.pos += 1;
                    return Ok(Node::Func(name, args));
                }
                loop {
                    args.push(self.ternary()?);
                    match self.toks.get(self.pos) {
                        Some((Tok::Comma, _)) => self.pos += 1,
                        Some((Tok::RParen, _)) => {
                            self.pos += 1;
                            break;
                        }
                        None => {
                            return Err(TclError::with_code(
                                format!("unbalanced open paren\nin expression \"{}\"", self.src),
                                "TCL PARSE EXPR",
                            ))
                        }
                        _ => {
                            return Err(syntax("missing close parenthesis", self.src, self.here()))
                        }
                    }
                }
                Ok(Node::Func(name, args))
            }
            _ => Err(syntax("missing operand", self.src, here)),
        }
    }
}

pub fn parse_expr(src: &str) -> Result<Node, TclError> {
    let toks = lex(src)?;
    if toks.is_empty() {
        return Err(TclError::with_code(
            format!("empty expression\nin expression \"{src}\""),
            "TCL PARSE EXPR",
        ));
    }
    let mut p = P {
        toks,
        pos: 0,
        src,
        depth: 0,
    };
    let n = p.ternary()?;
    if let Some((t, at)) = p.toks.get(p.pos) {
        if matches!(t, Tok::RParen) {
            return Err(TclError::with_code(
                format!("unbalanced close paren\nin expression \"{src}\""),
                "TCL PARSE EXPR",
            ));
        }
        return Err(syntax("missing operator", src, *at));
    }
    Ok(n)
}

fn non_numeric(v: &V, op: &str) -> TclError {
    let s = v.to_str();
    let what = if s.is_empty() {
        "empty string".to_string()
    } else if bad_octal(&s) {
        "invalid octal number".to_string()
    } else if matches!(v.num(), Some(Num::Dbl(d)) if d.is_nan()) {
        "non-numeric floating-point value".to_string()
    } else {
        "non-numeric string".to_string()
    };
    TclError::with_code(
        format!("can't use {what} as operand of \"{op}\""),
        format!("ARITH DOMAIN {{{what}}}")
            .replace("ARITH DOMAIN {non-numeric string}", "TCL VALUE NUMBER"),
    )
}

fn domain() -> TclError {
    TclError::with_code(
        "domain error: argument not in valid range",
        "ARITH DOMAIN {domain error: argument not in valid range}",
    )
}

fn divzero() -> TclError {
    TclError::with_code("divide by zero", "ARITH DIVZERO {divide by zero}")
}

fn num_of(v: &V, op: &str) -> Result<Num, TclError> {
    match v.num() {
        Some(Num::Dbl(d)) if d.is_nan() => Err(non_numeric(v, op)),
        Some(n) => Ok(n),
        None => Err(non_numeric(v, op)),
    }
}

fn int_of(v: &V, op: &str) -> Result<i64, TclError> {
    match num_of(v, op)? {
        Num::Int(i) => Ok(i),
        Num::Dbl(_) => Err(TclError::with_code(
            format!("can't use floating-point value as operand of \"{op}\""),
            "ARITH DOMAIN {floating-point value}",
        )),
    }
}

fn truth(v: &V) -> Result<bool, TclError> {
    match v {
        V::I(i) => Ok(*i != 0),
        V::D(d) => Ok(*d != 0.0),
        V::S(s) => parse_bool(s).ok_or_else(|| {
            TclError::with_code(
                format!("expected boolean value but got \"{s}\""),
                "TCL VALUE NUMBER",
            )
        }),
    }
}

fn dbl(d: f64) -> Result<V, TclError> {
    if d.is_nan() {
        Err(domain())
    } else {
        Ok(V::D(d))
    }
}

fn ipow(base: i64, exp: i64) -> Result<i64, TclError> {
    if exp < 0 {
        return match base {
            0 => Err(TclError::with_code(
                "exponentiation of zero by negative power",
                "ARITH DOMAIN {exponentiation of zero by negative power}",
            )),
            1 => Ok(1),
            -1 => Ok(if exp % 2 == 0 { 1 } else { -1 }),
            _ => Ok(0),
        };
    }
    let mut r: i64 = 1;
    let mut b = base;
    let mut e = exp;
    while e > 0 {
        if e & 1 == 1 {
            r = r.wrapping_mul(b);
        }
        b = b.wrapping_mul(b);
        e >>= 1;
    }
    Ok(r)
}

fn compare(a: &V, b: &V) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.num(), b.num()) {
        (Some(Num::Int(x)), Some(Num::Int(y))) => x.cmp(&y),
        (Some(x), Some(y)) => {
            let (x, y) = (x.to_f64(), y.to_f64());
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
        _ => a.to_str().cmp(&b.to_str()),
    }
}

fn arith(op: &str, a: &V, b: &V) -> Result<V, TclError> {
    let x = num_of(a, op)?;
    let y = num_of(b, op)?;
    match (x, y) {
        (Num::Int(x), Num::Int(y)) => Ok(V::I(match op {
            "+" => x.wrapping_add(y),
            "-" => x.wrapping_sub(y),
            "*" => x.wrapping_mul(y),
            "/" => {
                if y == 0 {
                    return Err(divzero());
                }
                let q = x.wrapping_div(y);
                if (x % y != 0) && ((x < 0) != (y < 0)) {
                    q - 1
                } else {
                    q
                }
            }
            "%" => {
                if y == 0 {
                    return Err(divzero());
                }
                let r = x.wrapping_rem(y);
                if r != 0 && ((r < 0) != (y < 0)) {
                    r + y
                } else {
                    r
                }
            }
            "**" => ipow(x, y)?,
            _ => 0,
        })),
        (x, y) => {
            if op == "%" {
                return Err(TclError::with_code(
                    format!("can't use floating-point value as operand of \"{op}\""),
                    "ARITH DOMAIN {floating-point value}",
                ));
            }
            let (x, y) = (x.to_f64(), y.to_f64());
            dbl(match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                "/" => {
                    if y == 0.0 && x == 0.0 {
                        return Err(domain());
                    }
                    x / y
                }
                "**" => {
                    if x == 0.0 && y < 0.0 {
                        return Err(TclError::with_code(
                            "exponentiation of zero by negative power",
                            "ARITH DOMAIN {exponentiation of zero by negative power}",
                        ));
                    }
                    x.powf(y)
                }
                _ => 0.0,
            })
        }
    }
}

impl Interp {
    pub(crate) fn expr_parsed(&mut self, src: &str) -> Result<Rc<Node>, TclError> {
        if let Some(n) = self.expr_cache.get(src) {
            return Ok(n.clone());
        }
        let n = Rc::new(parse_expr(src)?);
        if src.len() < 10_000 {
            if self.expr_cache.len() > 4000 {
                self.expr_cache.clear();
            }
            self.expr_cache.insert(src.to_string(), n.clone());
        }
        Ok(n)
    }

    /// Evaluate an expression to its string result.
    pub(crate) fn expr(&mut self, src: &str) -> TclResult {
        let n = self.expr_parsed(src)?;
        let r = self.ev(&n);
        let v = r?;
        match v {
            V::D(d) if d.is_nan() => Err(domain()),
            V::S(s) => match parse_num(&s) {
                Some(Num::Dbl(d)) if d.is_nan() => Err(domain()),
                Some(n) if !bad_octal(&s) => Ok(n.to_tcl()),
                _ => Ok(s),
            },
            v => Ok(v.to_str()),
        }
    }

    /// Evaluate an expression as a condition.
    pub(crate) fn expr_bool(&mut self, src: &str) -> Result<bool, TclError> {
        let n = self.expr_parsed(src)?;
        let r = self.ev(&n);
        truth(&r?)
    }

    fn ev(&mut self, n: &Node) -> Result<V, TclError> {
        if crate::interp::stack_exceeded() {
            return Err(TclError::with_code(
                "too many nested evaluations (infinite loop?)",
                "TCL LIMIT STACK",
            ));
        }
        Ok(match n {
            Node::Num(Num::Int(i)) => V::I(*i),
            Node::Num(Num::Dbl(d)) => V::D(*d),
            Node::Str(s) => V::S(s.clone()),
            Node::Parts(p) => V::S(self.subst_parts(p)?),
            Node::Sub(p) => V::S(self.subst_parts(std::slice::from_ref(p))?),
            Node::Unary(op, e) => {
                let v = self.ev(e)?;
                unary_op(op, v)?
            }
            Node::Tern(c, a, b) => {
                let cv = self.ev(c)?;
                if truth(&cv)? {
                    self.ev(a)?
                } else {
                    self.ev(b)?
                }
            }
            Node::Bin(op, a, b) => {
                let op = *op;
                if op == "&&" || op == "||" {
                    let av = self.ev(a)?;
                    let at = truth(&av)?;
                    if op == "&&" && !at {
                        return Ok(V::I(0));
                    }
                    if op == "||" && at {
                        return Ok(V::I(1));
                    }
                    let bv = self.ev(b)?;
                    return Ok(V::I(i64::from(truth(&bv)?)));
                }
                let av = self.ev(a)?;
                let bv = self.ev(b)?;
                binop(op, &av, &bv)?
            }
            Node::Func(name, args) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.ev(a)?);
                }
                self.call_func(name, vals)?
            }
        })
    }

    fn call_func(&mut self, name: &str, args: Vec<V>) -> Result<V, TclError> {
        let short = name.strip_prefix("::").unwrap_or(name);
        let short = short.strip_prefix("tcl::mathfunc::").unwrap_or(short);
        let user = format!("tcl::mathfunc::{short}");
        // user-defined functions take precedence when defined as procs
        if let Some((_, crate::interp::Command::Proc(_))) = self.resolve_cmd(&user) {
            let mut w = vec![user];
            w.extend(args.iter().map(|a| a.to_str()));
            return Ok(V::S(self.invoke(&w)?));
        }
        match math_func(self, short, &args) {
            Some(r) => r,
            None => {
                let mut w = vec![user];
                w.extend(args.iter().map(|a| a.to_str()));
                Ok(V::S(self.invoke(&w)?))
            }
        }
    }
}

#[inline(never)]
fn unary_op(op: &str, v: V) -> Result<V, TclError> {
    Ok(match op {
        "-" => match num_of(&v, op)? {
            Num::Int(i) => V::I(i.wrapping_neg()),
            Num::Dbl(d) => V::D(-d),
        },
        "+" => match num_of(&v, op)? {
            Num::Int(i) => V::I(i),
            Num::Dbl(d) => V::D(d),
        },
        "~" => V::I(!int_of(&v, op)?),
        _ => {
            let b = match &v {
                V::S(s) => match parse_num(s) {
                    Some(Num::Int(i)) => i != 0,
                    Some(Num::Dbl(d)) => d != 0.0,
                    None => parse_bool(s).ok_or_else(|| non_numeric(&v, "!"))?,
                },
                other => truth(other)?,
            };
            V::I(i64::from(!b))
        }
    })
}

#[inline(never)]
fn binop(op: &'static str, av: &V, bv: &V) -> Result<V, TclError> {
    Ok(match op {
        "+" | "-" | "*" | "/" | "%" | "**" => arith(op, av, bv)?,
        "<<" | ">>" => {
            let x = int_of(av, op)?;
            let y = int_of(bv, op)?;
            if y < 0 {
                return Err(TclError::with_code(
                    "negative shift argument",
                    "ARITH DOMAIN {negative shift argument}",
                ));
            }
            V::I(if op == "<<" {
                if y >= 64 {
                    0
                } else {
                    x.wrapping_shl(y as u32)
                }
            } else if y >= 64 {
                if x < 0 {
                    -1
                } else {
                    0
                }
            } else {
                x >> y
            })
        }
        "&" | "|" | "^" => {
            let x = int_of(av, op)?;
            let y = int_of(bv, op)?;
            V::I(match op {
                "&" => x & y,
                "|" => x | y,
                _ => x ^ y,
            })
        }
        "<" | ">" | "<=" | ">=" | "==" | "!=" => {
            use std::cmp::Ordering::*;
            let nan = matches!(av.num(), Some(Num::Dbl(d)) if d.is_nan())
                || matches!(bv.num(), Some(Num::Dbl(d)) if d.is_nan());
            let o = compare(av, bv);
            let r = if nan {
                op == "!="
            } else {
                match op {
                    "<" => o == Less,
                    ">" => o == Greater,
                    "<=" => o != Greater,
                    ">=" => o != Less,
                    "==" => o == Equal,
                    _ => o != Equal,
                }
            };
            V::I(i64::from(r))
        }
        "eq" => V::I(i64::from(av.to_str() == bv.to_str())),
        "ne" => V::I(i64::from(av.to_str() != bv.to_str())),
        "in" | "ni" => {
            let l = crate::list::parse_list(&bv.to_str())?;
            let s = av.to_str();
            let found = l.contains(&s);
            V::I(i64::from(if op == "in" { found } else { !found }))
        }
        _ => return Err(TclError::msg(format!("unknown operator \"{op}\""))),
    })
}

fn arity(name: &str, args: &[V], n: usize) -> Result<(), TclError> {
    if args.len() < n {
        Err(TclError::with_code(
            format!("too few arguments for math function \"{name}\""),
            "TCL WRONGARGS",
        ))
    } else if args.len() > n {
        Err(TclError::with_code(
            format!("too many arguments for math function \"{name}\""),
            "TCL WRONGARGS",
        ))
    } else {
        Ok(())
    }
}

fn arg_f(name: &str, v: &V) -> Result<f64, TclError> {
    match v.num() {
        Some(Num::Dbl(d)) if d.is_nan() => Err(non_numeric(v, name)),
        Some(n) => Ok(n.to_f64()),
        None => {
            let s = v.to_str();
            Err(TclError::with_code(
                format!("expected floating-point number but got \"{s}\""),
                "TCL VALUE NUMBER",
            ))
        }
    }
}

fn arg_n(v: &V) -> Result<Num, TclError> {
    match v.num() {
        Some(n) => Ok(n),
        None => {
            let s = v.to_str();
            Err(TclError::with_code(
                format!("expected floating-point number but got \"{s}\""),
                "TCL VALUE NUMBER",
            ))
        }
    }
}

fn to_int(d: f64) -> Result<i64, TclError> {
    if !d.is_finite() {
        return Err(TclError::with_code(
            "integer value too large to represent",
            "ARITH IOVERFLOW {integer value too large to represent}",
        ));
    }
    Ok(d.trunc() as i64)
}

/// Built-in math functions. None if `name` is not one.
fn math_func(interp: &mut Interp, name: &str, a: &[V]) -> Option<Result<V, TclError>> {
    let one = |f: fn(f64) -> f64| -> Result<V, TclError> {
        arity(name, a, 1)?;
        dbl(f(arg_f(name, &a[0])?))
    };
    let two = |f: fn(f64, f64) -> f64| -> Result<V, TclError> {
        arity(name, a, 2)?;
        dbl(f(arg_f(name, &a[0])?, arg_f(name, &a[1])?))
    };
    Some(match name {
        "sin" => one(f64::sin),
        "cos" => one(f64::cos),
        "tan" => one(f64::tan),
        "asin" => one(f64::asin),
        "acos" => one(f64::acos),
        "atan" => one(f64::atan),
        "sinh" => one(f64::sinh),
        "cosh" => one(f64::cosh),
        "tanh" => one(f64::tanh),
        "exp" => one(f64::exp),
        "log" => one(f64::ln),
        "log10" => one(f64::log10),
        "sqrt" => one(f64::sqrt),
        "ceil" => one(f64::ceil),
        "floor" => one(f64::floor),
        "atan2" => two(f64::atan2),
        "pow" => two(f64::powf),
        "hypot" => two(f64::hypot),
        "fmod" => (|| {
            arity(name, a, 2)?;
            let y = arg_f(name, &a[1])?;
            let x = arg_f(name, &a[0])?;
            if y == 0.0 {
                return Err(domain());
            }
            dbl(x % y)
        })(),
        "double" => (|| {
            arity(name, a, 1)?;
            dbl(arg_f(name, &a[0])?)
        })(),
        "int" | "wide" | "entier" => (|| {
            arity(name, a, 1)?;
            Ok(V::I(match arg_n(&a[0])? {
                Num::Int(i) => i,
                Num::Dbl(d) => to_int(d)?,
            }))
        })(),
        "round" => (|| {
            arity(name, a, 1)?;
            Ok(V::I(match arg_n(&a[0])? {
                Num::Int(i) => i,
                Num::Dbl(d) => to_int(d.round())?,
            }))
        })(),
        "abs" => (|| {
            arity(name, a, 1)?;
            Ok(match arg_n(&a[0])? {
                Num::Int(i) => V::I(i.wrapping_abs()),
                Num::Dbl(d) => V::D(d.abs()),
            })
        })(),
        "bool" => (|| {
            arity(name, a, 1)?;
            Ok(V::I(i64::from(truth(&a[0])?)))
        })(),
        "isqrt" => (|| {
            arity(name, a, 1)?;
            let v = match arg_n(&a[0])? {
                Num::Int(i) => i as f64,
                Num::Dbl(d) => d,
            };
            if v < 0.0 {
                return Err(TclError::with_code(
                    "square root of negative argument",
                    "ARITH DOMAIN {square root of negative argument}",
                ));
            }
            let mut r = v.sqrt().floor() as i64;
            if let Num::Int(i) = arg_n(&a[0])? {
                while r > 0 && r.checked_mul(r).is_none_or(|x| x > i) {
                    r -= 1;
                }
                while (r + 1).checked_mul(r + 1).is_some_and(|x| x <= i) {
                    r += 1;
                }
            }
            Ok(V::I(r))
        })(),
        "max" | "min" => (|| {
            if a.is_empty() {
                return Err(TclError::with_code(
                    format!("too few arguments for math function \"{name}\""),
                    "TCL WRONGARGS",
                ));
            }
            let mut best = a[0].clone();
            let mut bn = arg_n(&best)?;
            for v in &a[1..] {
                let n = arg_n(v)?;
                let better = if name == "max" {
                    n.to_f64() > bn.to_f64()
                } else {
                    n.to_f64() < bn.to_f64()
                };
                if better {
                    best = v.clone();
                    bn = n;
                }
            }
            let _ = best;
            Ok(match bn {
                Num::Int(i) => V::I(i),
                Num::Dbl(d) => V::D(d),
            })
        })(),
        "rand" => (|| {
            arity(name, a, 0)?;
            Ok(V::D(next_rand(interp)))
        })(),
        "srand" => (|| {
            arity(name, a, 1)?;
            let s = match arg_n(&a[0])? {
                Num::Int(i) => i,
                Num::Dbl(_) => {
                    return Err(TclError::with_code(
                        format!("expected integer but got \"{}\"", a[0].to_str()),
                        "TCL VALUE NUMBER",
                    ))
                }
            };
            let mut seed = (s % 2147483647) & 0x7fffffff;
            if seed == 0 || seed == 0x7fffffff {
                seed ^= 123459876;
            }
            interp.rand_seed = seed as u64;
            Ok(V::D(next_rand(interp)))
        })(),
        _ => return None,
    })
}

fn next_rand(interp: &mut Interp) -> f64 {
    const IA: i64 = 16807;
    const IM: i64 = 2147483647;
    const IQ: i64 = 127773;
    const IR: i64 = 2836;
    let mut seed = interp.rand_seed as i64;
    let tmp = seed / IQ;
    seed = IA * (seed - tmp * IQ) - IR * tmp;
    if seed < 0 {
        seed += IM;
    }
    interp.rand_seed = seed as u64;
    seed as f64 * (1.0 / IM as f64)
}

/// Names of the built-in math functions (for `info functions`).
pub const MATH_FUNCS: &[&str] = &[
    "abs", "acos", "asin", "atan", "atan2", "bool", "ceil", "cos", "cosh", "double", "entier",
    "exp", "floor", "fmod", "hypot", "int", "isqrt", "log", "log10", "max", "min", "pow", "rand",
    "round", "sin", "sinh", "sqrt", "srand", "tan", "tanh", "wide",
];

/// Evaluate a math function by name with string arguments (for `tcl::mathfunc::*` commands).
pub fn call_math_func(interp: &mut Interp, name: &str, args: &[String]) -> TclResult {
    let vals: Vec<V> = args.iter().map(|s| V::S(s.clone())).collect();
    match math_func(interp, name, &vals) {
        Some(r) => r.map(|v| v.to_str()),
        None => Err(TclError::msg(format!("unknown math function \"{name}\""))),
    }
}

/// Apply a binary or unary operator to string operands (for `tcl::mathop::*`).
pub fn call_math_op(interp: &mut Interp, op: &str, args: &[String]) -> TclResult {
    let _ = interp;
    let vals: Vec<V> = args.iter().map(|s| V::S(s.clone())).collect();
    let r = match (op, vals.as_slice()) {
        ("-", [a]) => match num_of(a, op)? {
            Num::Int(i) => V::I(i.wrapping_neg()),
            Num::Dbl(d) => V::D(-d),
        },
        ("!", [a]) => V::I(i64::from(!truth(a)?)),
        ("~", [a]) => V::I(!int_of(a, op)?),
        ("+" | "*", _) => {
            let mut acc = if op == "+" { V::I(0) } else { V::I(1) };
            for v in &vals {
                acc = arith(op, &acc, v)?;
            }
            acc
        }
        ("-" | "/", [first, rest @ ..]) if !rest.is_empty() => {
            let mut acc = first.clone();
            for v in rest {
                acc = arith(op, &acc, v)?;
            }
            acc
        }
        ("/", [a]) => arith("/", &V::D(1.0), a)?,
        ("%" | "**" | "<<" | ">>", [a, b]) => match op {
            "%" | "**" => arith(op, a, b)?,
            _ => {
                let x = int_of(a, op)?;
                let y = int_of(b, op)?;
                if y < 0 {
                    return Err(TclError::msg("negative shift argument"));
                }
                V::I(if op == "<<" {
                    if y >= 64 {
                        0
                    } else {
                        x.wrapping_shl(y as u32)
                    }
                } else {
                    x >> y.min(63)
                })
            }
        },
        ("&" | "|" | "^", _) => {
            let mut acc: i64 = if op == "&" { -1 } else { 0 };
            for v in &vals {
                let x = int_of(v, op)?;
                acc = match op {
                    "&" => acc & x,
                    "|" => acc | x,
                    _ => acc ^ x,
                };
            }
            V::I(acc)
        }
        ("eq" | "==" | "<" | ">" | "<=" | ">=" | "!=" | "ne", _) => {
            use std::cmp::Ordering::*;
            let mut ok = true;
            for w in vals.windows(2) {
                let o = if op == "eq" || op == "ne" {
                    w[0].to_str().cmp(&w[1].to_str())
                } else {
                    compare(&w[0], &w[1])
                };
                let r = match op {
                    "<" => o == Less,
                    ">" => o == Greater,
                    "<=" => o != Greater,
                    ">=" => o != Less,
                    "==" | "eq" => o == Equal,
                    _ => o != Equal,
                };
                ok &= r;
            }
            V::I(i64::from(ok))
        }
        ("in" | "ni", [a, b]) => {
            let l = crate::list::parse_list(&b.to_str())?;
            let f = l.iter().any(|x| *x == a.to_str());
            V::I(i64::from(if op == "in" { f } else { !f }))
        }
        _ => {
            return Err(TclError::with_code(
                format!("wrong # args: should be \"::tcl::mathop::{op} ...\""),
                "TCL WRONGARGS",
            ))
        }
    };
    Ok(r.to_str())
}
