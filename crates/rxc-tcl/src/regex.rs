// SPDX-License-Identifier: MIT
//! A backtracking regular-expression engine for Tcl ARE syntax (`regexp`, `regsub`,
//! `switch -regexp`, `lsearch -regexp`).
//!
//! Supported: literals, `.`, bracket expressions with ranges, `[:class:]`, `[.c.]`,
//! `[=c=]`, escapes (`\d \w \s \D \W \S`, `\m \M \y \Y \A \Z`, `\uXXXX`, `\xHH`, `\n` ...),
//! groups (capturing, `(?:...)`, lookahead `(?=...)` `(?!...)`), alternation, all
//! quantifiers including bounds and non-greedy forms, back-references, anchors, the
//! `***=` director and embedded options `(?ixnpwqc)`. Matching follows Tcl's rule that
//! the overall match is the longest (or, for a non-greedy RE, the shortest) at the
//! earliest position; group contents follow Perl-like priority.

use crate::TclError;

const MAX_PROG: usize = 200_000;
const MAX_STEPS: u64 = 10_000_000;
const MAX_DEPTH: usize = 250;

#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    pub nocase: bool,
    pub linestop: bool,
    pub lineanchor: bool,
    pub expanded: bool,
    pub quote: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Named {
    Alpha,
    Upper,
    Lower,
    Digit,
    Xdigit,
    Alnum,
    Print,
    Blank,
    Space,
    Punct,
    Graph,
    Cntrl,
    Word,
}

fn named_match(n: Named, c: char) -> bool {
    match n {
        Named::Alpha => c.is_alphabetic(),
        Named::Upper => c.is_uppercase(),
        Named::Lower => c.is_lowercase(),
        Named::Digit => c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric()),
        Named::Xdigit => c.is_ascii_hexdigit(),
        Named::Alnum => c.is_alphanumeric(),
        Named::Print => !c.is_control(),
        Named::Blank => c == ' ' || c == '\t',
        Named::Space => c.is_whitespace(),
        Named::Punct => {
            c.is_ascii_punctuation()
                || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace() && !c.is_control())
        }
        Named::Graph => !c.is_control() && !c.is_whitespace(),
        Named::Cntrl => c.is_control(),
        Named::Word => c.is_alphanumeric() || c == '_',
    }
}

#[derive(Debug, Clone)]
enum Item {
    Ch(char),
    Range(char, char),
    Named(Named, bool),
}

#[derive(Debug, Clone)]
struct Class {
    items: Vec<Item>,
    neg: bool,
}

impl Class {
    fn matches(&self, c: char, nocase: bool) -> bool {
        let test = |c: char| {
            self.items.iter().any(|it| match it {
                Item::Ch(x) => *x == c,
                Item::Range(a, b) => *a <= c && c <= *b,
                Item::Named(n, neg) => named_match(*n, c) != *neg,
            })
        };
        let mut m = test(c);
        if !m && nocase {
            let l = c.to_lowercase().next().unwrap_or(c);
            let u = c.to_uppercase().next().unwrap_or(c);
            m = test(l) || test(u);
        }
        m != self.neg
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Assert {
    Bol,
    Eol,
    StrStart,
    StrEnd,
    WordB,
    NotWordB,
    WordStart,
    WordEnd,
}

#[derive(Debug, Clone)]
enum Ast {
    Empty,
    Char(char),
    Any,
    Class(usize),
    Group(Box<Ast>, Option<usize>),
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat {
        ast: Box<Ast>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Assert(Assert),
    Backref(usize),
    Look(Box<Ast>, bool),
}

#[derive(Debug, Clone)]
enum Inst {
    Char(char),
    Any,
    Class(usize),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Check(usize),
    Assert(Assert),
    Backref(usize),
    Look { neg: bool, next: usize },
    Match,
}

/// A compiled regular expression.
#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    /// number of capturing groups (not counting the whole match)
    pub ngroups: usize,
    nslots: usize,
    flags: Flags,
    exhaustive: bool,
    prefer_short: bool,
    anchored: bool,
}

fn cerr(msg: &str) -> TclError {
    TclError::with_code(
        format!("couldn't compile regular expression pattern: {msg}"),
        "REGEXP COMPILE",
    )
}

struct Parser {
    p: Vec<char>,
    i: usize,
    flags: Flags,
    ngroups: usize,
    classes: Vec<Class>,
    depth: usize,
    has_alt: bool,
    backrefs: Vec<usize>,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.p.get(self.i).copied()
    }

    fn skip_expanded(&mut self) {
        if !self.flags.expanded {
            return;
        }
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => self.i += 1,
                Some('#') => {
                    while let Some(c) = self.peek() {
                        self.i += 1;
                        if c == '\n' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn alt(&mut self) -> Result<Ast, TclError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH || crate::interp::stack_exceeded() {
            return Err(cerr("nesting too deep"));
        }
        let mut branches = vec![self.concat()?];
        while self.peek() == Some('|') {
            self.i += 1;
            self.has_alt = true;
            branches.push(self.concat()?);
        }
        self.depth -= 1;
        Ok(if branches.len() == 1 {
            branches.pop().unwrap_or(Ast::Empty)
        } else {
            Ast::Alt(branches)
        })
    }

    fn concat(&mut self) -> Result<Ast, TclError> {
        let mut items = Vec::new();
        loop {
            self.skip_expanded();
            match self.peek() {
                None | Some('|') | Some(')') => break,
                _ => {}
            }
            let atom = self.atom()?;
            let atom = self.quantifiers(atom)?;
            items.push(atom);
        }
        Ok(match items.len() {
            0 => Ast::Empty,
            1 => items.pop().unwrap_or(Ast::Empty),
            _ => Ast::Concat(items),
        })
    }

    fn quantifiers(&mut self, mut atom: Ast) -> Result<Ast, TclError> {
        loop {
            self.skip_expanded();
            let (min, max) = match self.peek() {
                Some('*') => {
                    self.i += 1;
                    (0, None)
                }
                Some('+') => {
                    self.i += 1;
                    (1, None)
                }
                Some('?') => {
                    self.i += 1;
                    (0, Some(1))
                }
                Some('{') => match self.bound()? {
                    Some(b) => b,
                    None => return Ok(atom),
                },
                _ => return Ok(atom),
            };
            let greedy = if self.peek() == Some('?') {
                self.i += 1;
                false
            } else {
                true
            };
            if matches!(atom, Ast::Assert(_) | Ast::Look(..)) {
                return Err(cerr("quantifier operand invalid"));
            }
            if matches!(atom, Ast::Repeat { .. }) {
                // Tcl rejects a** etc.
                return Err(cerr("quantifier operand invalid"));
            }
            atom = Ast::Repeat {
                ast: Box::new(atom),
                min,
                max,
                greedy,
            };
        }
    }

    /// `{m}`, `{m,}`, `{m,n}` at `{`. None if not a bound (then `{` is an error in ARE).
    fn bound(&mut self) -> Result<Option<(u32, Option<u32>)>, TclError> {
        let start = self.i;
        self.i += 1;
        let num = |s: &mut Parser| -> Option<u32> {
            let b = s.i;
            while s.peek().is_some_and(|c| c.is_ascii_digit()) {
                s.i += 1;
            }
            if s.i == b {
                return None;
            }
            let t: String = s.p[b..s.i].iter().collect();
            t.parse().ok()
        };
        let Some(m) = num(self) else {
            self.i = start;
            return Err(cerr("invalid repetition count(s)"));
        };
        let max = if self.peek() == Some(',') {
            self.i += 1;
            num(self)
        } else {
            Some(m)
        };
        if self.peek() != Some('}') {
            return Err(cerr("invalid repetition count(s)"));
        }
        self.i += 1;
        if m > 255 || max.is_some_and(|x| x > 255 || x < m) {
            return Err(cerr("invalid repetition count(s)"));
        }
        Ok(Some((m, max)))
    }

    fn add_class(&mut self, c: Class) -> Ast {
        self.classes.push(c);
        Ast::Class(self.classes.len() - 1)
    }

    fn atom(&mut self) -> Result<Ast, TclError> {
        let Some(c) = self.peek() else {
            return Ok(Ast::Empty);
        };
        self.i += 1;
        match c {
            '(' => {
                if self.peek() == Some('?') {
                    let k = self.p.get(self.i + 1).copied();
                    match k {
                        Some(':') => {
                            self.i += 2;
                            let inner = self.alt()?;
                            self.close()?;
                            return Ok(Ast::Group(Box::new(inner), None));
                        }
                        Some('=') | Some('!') => {
                            self.i += 2;
                            let inner = self.alt()?;
                            self.close()?;
                            return Ok(Ast::Look(Box::new(inner), k == Some('!')));
                        }
                        _ => return Err(cerr("quantifier operand invalid")),
                    }
                }
                self.ngroups += 1;
                let n = self.ngroups;
                let inner = self.alt()?;
                self.close()?;
                Ok(Ast::Group(Box::new(inner), Some(n)))
            }
            ')' => Err(cerr("parentheses () not balanced")),
            '*' | '+' | '?' => Err(cerr("quantifier operand invalid")),
            '{' => {
                self.i -= 1;
                if self.p.get(self.i + 1).is_some_and(|c| c.is_ascii_digit()) {
                    Err(cerr("quantifier operand invalid"))
                } else {
                    self.i += 1;
                    Ok(Ast::Char('{'))
                }
            }
            '^' => Ok(Ast::Assert(Assert::Bol)),
            '$' => Ok(Ast::Assert(Assert::Eol)),
            '.' => Ok(Ast::Any),
            '[' => self.bracket(),
            '\\' => self.escape(),
            c => Ok(Ast::Char(c)),
        }
    }

    fn close(&mut self) -> Result<(), TclError> {
        if self.peek() == Some(')') {
            self.i += 1;
            Ok(())
        } else {
            Err(cerr("parentheses () not balanced"))
        }
    }

    fn escape_char(&mut self, c: char) -> Result<Option<char>, TclError> {
        let hex = |s: &mut Parser, max: usize| -> Option<char> {
            let b = s.i;
            while s.i - b < max && s.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                s.i += 1;
            }
            if s.i == b {
                return None;
            }
            let t: String = s.p[b..s.i].iter().collect();
            u32::from_str_radix(&t, 16).ok().and_then(char::from_u32)
        };
        Ok(Some(match c {
            'a' => '\u{7}',
            'b' => '\u{8}',
            'B' => '\\',
            'e' => '\u{1b}',
            'f' => '\u{c}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\u{b}',
            'c' => {
                let x = self
                    .peek()
                    .ok_or_else(|| cerr("invalid escape \\ sequence"))?;
                self.i += 1;
                char::from_u32((x as u32) & 0x1f).unwrap_or('\0')
            }
            'u' => hex(self, 4).ok_or_else(|| cerr("invalid escape \\ sequence"))?,
            'U' => hex(self, 8).ok_or_else(|| cerr("invalid escape \\ sequence"))?,
            'x' => hex(self, 8).ok_or_else(|| cerr("invalid escape \\ sequence"))?,
            '0' => {
                let b = self.i;
                while self.i - b < 3 && self.peek().is_some_and(|c| ('0'..='7').contains(&c)) {
                    self.i += 1;
                }
                let t: String = self.p[b..self.i].iter().collect();
                if t.is_empty() {
                    '\0'
                } else {
                    char::from_u32(u32::from_str_radix(&t, 8).unwrap_or(0)).unwrap_or('\0')
                }
            }
            c if c.is_alphanumeric() => return Ok(None),
            c => c,
        }))
    }

    fn escape(&mut self) -> Result<Ast, TclError> {
        let Some(c) = self.peek() else {
            return Err(cerr("invalid escape \\ sequence"));
        };
        self.i += 1;
        let class = |n: Named, neg: bool| Class {
            items: vec![Item::Named(n, false)],
            neg,
        };
        match c {
            'd' => return Ok(self.add_class(class(Named::Digit, false))),
            'D' => return Ok(self.add_class(class(Named::Digit, true))),
            's' => return Ok(self.add_class(class(Named::Space, false))),
            'S' => return Ok(self.add_class(class(Named::Space, true))),
            'w' => return Ok(self.add_class(class(Named::Word, false))),
            'W' => return Ok(self.add_class(class(Named::Word, true))),
            'A' => return Ok(Ast::Assert(Assert::StrStart)),
            'Z' => return Ok(Ast::Assert(Assert::StrEnd)),
            'm' => return Ok(Ast::Assert(Assert::WordStart)),
            'M' => return Ok(Ast::Assert(Assert::WordEnd)),
            'y' => return Ok(Ast::Assert(Assert::WordB)),
            'Y' => return Ok(Ast::Assert(Assert::NotWordB)),
            '1'..='9' => {
                let b = self.i - 1;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
                let t: String = self.p[b..self.i].iter().collect();
                let mut n: usize = t.parse().unwrap_or(0);
                // take only as many digits as name an existing group
                while n > self.ngroups && n >= 10 {
                    n /= 10;
                    self.i -= 1;
                }
                if n == 0 || n > self.ngroups {
                    return Err(cerr("invalid backreference number"));
                }
                self.backrefs.push(n);
                return Ok(Ast::Backref(n));
            }
            _ => {}
        }
        match self.escape_char(c)? {
            Some(ch) => Ok(Ast::Char(ch)),
            None => Err(cerr("invalid escape \\ sequence")),
        }
    }

    fn bracket(&mut self) -> Result<Ast, TclError> {
        let mut neg = false;
        if self.peek() == Some('^') {
            neg = true;
            self.i += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return Err(cerr("brackets [] not balanced"));
            };
            if c == ']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            let start = match self.bracket_elem()? {
                BElem::Item(it) => {
                    items.push(it);
                    continue;
                }
                BElem::Char(c) => c,
            };
            if self.peek() == Some('-') && self.p.get(self.i + 1).is_some_and(|&c| c != ']') {
                self.i += 1;
                let end = match self.bracket_elem()? {
                    BElem::Char(c) => c,
                    BElem::Item(_) => return Err(cerr("invalid character range")),
                };
                if end < start {
                    return Err(cerr("invalid character range"));
                }
                items.push(Item::Range(start, end));
            } else {
                items.push(Item::Ch(start));
            }
        }
        if neg && self.flags.linestop {
            items.push(Item::Ch('\n'));
        }
        Ok(self.add_class(Class { items, neg }))
    }

    fn bracket_elem(&mut self) -> Result<BElem, TclError> {
        let Some(c) = self.peek() else {
            return Err(cerr("brackets [] not balanced"));
        };
        self.i += 1;
        if c == '[' {
            if let Some(k @ (':' | '.' | '=')) = self.peek() {
                let b = self.i + 1;
                let mut j = b;
                while j + 1 < self.p.len() && !(self.p[j] == k && self.p[j + 1] == ']') {
                    j += 1;
                }
                if j + 1 >= self.p.len() {
                    return Err(cerr("brackets [] not balanced"));
                }
                let name: String = self.p[b..j].iter().collect();
                self.i = j + 2;
                if k == ':' {
                    let n = match name.as_str() {
                        "alpha" => Named::Alpha,
                        "upper" => Named::Upper,
                        "lower" => Named::Lower,
                        "digit" => Named::Digit,
                        "xdigit" => Named::Xdigit,
                        "alnum" => Named::Alnum,
                        "print" => Named::Print,
                        "blank" => Named::Blank,
                        "space" => Named::Space,
                        "punct" => Named::Punct,
                        "graph" => Named::Graph,
                        "cntrl" => Named::Cntrl,
                        _ => return Err(cerr("invalid character class")),
                    };
                    return Ok(BElem::Item(Item::Named(n, false)));
                }
                let mut it = name.chars();
                return match (it.next(), it.next()) {
                    (Some(ch), None) => Ok(BElem::Char(ch)),
                    _ => match name.as_str() {
                        "space" => Ok(BElem::Char(' ')),
                        "tab" => Ok(BElem::Char('\t')),
                        "newline" => Ok(BElem::Char('\n')),
                        _ => Err(cerr("invalid collating element")),
                    },
                };
            }
            return Ok(BElem::Char('['));
        }
        if c == '\\' {
            let Some(e) = self.peek() else {
                return Err(cerr("brackets [] not balanced"));
            };
            self.i += 1;
            let named = match e {
                'd' => Some((Named::Digit, false)),
                'D' => Some((Named::Digit, true)),
                's' => Some((Named::Space, false)),
                'S' => Some((Named::Space, true)),
                'w' => Some((Named::Word, false)),
                'W' => Some((Named::Word, true)),
                _ => None,
            };
            if let Some((n, neg)) = named {
                return Ok(BElem::Item(Item::Named(n, neg)));
            }
            return match self.escape_char(e)? {
                Some(ch) => Ok(BElem::Char(ch)),
                None => Err(cerr("invalid escape \\ sequence")),
            };
        }
        Ok(BElem::Char(c))
    }
}

enum BElem {
    Char(char),
    Item(Item),
}

fn can_be_empty(a: &Ast) -> bool {
    match a {
        Ast::Empty | Ast::Assert(_) | Ast::Look(..) => true,
        Ast::Char(_) | Ast::Any | Ast::Class(_) => false,
        Ast::Backref(_) => true,
        Ast::Group(g, _) => can_be_empty(g),
        Ast::Concat(v) => v.iter().all(can_be_empty),
        Ast::Alt(v) => v.iter().any(can_be_empty),
        Ast::Repeat { ast, min, .. } => *min == 0 || can_be_empty(ast),
    }
}

/// Tcl's preference rule: Some(true) longest, Some(false) shortest, None no preference.
fn preference(a: &Ast) -> Option<bool> {
    match a {
        Ast::Alt(v) if v.len() > 1 => Some(true),
        Ast::Group(g, _) => preference(g),
        Ast::Repeat {
            ast,
            min,
            max,
            greedy,
        } => {
            if Some(*min) == *max && *min != 1 && *greedy {
                preference(ast).or(Some(true))
            } else if Some(*min) == *max && *greedy {
                preference(ast)
            } else {
                Some(*greedy)
            }
        }
        Ast::Concat(v) => v.iter().find_map(preference),
        _ => None,
    }
}

fn has_greedy(a: &Ast) -> bool {
    match a {
        Ast::Repeat { ast, greedy, .. } => *greedy || has_greedy(ast),
        Ast::Group(g, _) | Ast::Look(g, _) => has_greedy(g),
        Ast::Concat(v) | Ast::Alt(v) => v.iter().any(has_greedy),
        _ => false,
    }
}

struct Compiler {
    prog: Vec<Inst>,
    nslots: usize,
}

impl Compiler {
    fn emit(&mut self, i: Inst) -> Result<usize, TclError> {
        if self.prog.len() >= MAX_PROG {
            return Err(cerr("regular expression is too big"));
        }
        self.prog.push(i);
        Ok(self.prog.len() - 1)
    }

    fn patch_split2(&mut self, at: usize, b: usize) {
        if let Some(Inst::Split(_, y)) = self.prog.get_mut(at) {
            *y = b;
        }
    }

    fn patch_split1(&mut self, at: usize, a: usize) {
        if let Some(Inst::Split(x, _)) = self.prog.get_mut(at) {
            *x = a;
        }
    }

    fn patch_jmp(&mut self, at: usize, t: usize) {
        match self.prog.get_mut(at) {
            Some(Inst::Jmp(x)) => *x = t,
            Some(Inst::Look { next, .. }) => *next = t,
            _ => {}
        }
    }

    fn c(&mut self, a: &Ast) -> Result<(), TclError> {
        match a {
            Ast::Empty => {}
            Ast::Char(ch) => {
                self.emit(Inst::Char(*ch))?;
            }
            Ast::Any => {
                self.emit(Inst::Any)?;
            }
            Ast::Class(i) => {
                self.emit(Inst::Class(*i))?;
            }
            Ast::Assert(k) => {
                self.emit(Inst::Assert(*k))?;
            }
            Ast::Backref(n) => {
                self.emit(Inst::Backref(*n))?;
            }
            Ast::Group(g, cap) => {
                if let Some(n) = cap {
                    self.emit(Inst::Save(2 * n))?;
                    self.c(g)?;
                    self.emit(Inst::Save(2 * n + 1))?;
                } else {
                    self.c(g)?;
                }
            }
            Ast::Concat(v) => {
                for x in v {
                    self.c(x)?;
                }
            }
            Ast::Alt(v) => {
                let mut jumps = Vec::new();
                for (k, x) in v.iter().enumerate() {
                    if k + 1 < v.len() {
                        let s = self.emit(Inst::Split(0, 0))?;
                        self.patch_split1(s, s + 1);
                        self.c(x)?;
                        jumps.push(self.emit(Inst::Jmp(0))?);
                        let next = self.prog.len();
                        self.patch_split2(s, next);
                    } else {
                        self.c(x)?;
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.patch_jmp(j, end);
                }
            }
            Ast::Look(g, neg) => {
                let l = self.emit(Inst::Look { neg: *neg, next: 0 })?;
                self.c(g)?;
                self.emit(Inst::Match)?;
                let end = self.prog.len();
                self.patch_jmp(l, end);
            }
            Ast::Repeat {
                ast,
                min,
                max,
                greedy,
            } => {
                for _ in 0..*min {
                    self.c(ast)?;
                }
                let empty = can_be_empty(ast);
                match max {
                    None => {
                        let reg = if empty {
                            let r = self.nslots;
                            self.nslots += 1;
                            Some(r)
                        } else {
                            None
                        };
                        let l = self.emit(Inst::Split(0, 0))?;
                        if let Some(r) = reg {
                            self.emit(Inst::Save(r))?;
                        }
                        self.c(ast)?;
                        if let Some(r) = reg {
                            self.emit(Inst::Check(r))?;
                        }
                        self.emit(Inst::Jmp(l))?;
                        let exit = self.prog.len();
                        if *greedy {
                            self.prog[l] = Inst::Split(l + 1, exit);
                        } else {
                            self.prog[l] = Inst::Split(exit, l + 1);
                        }
                    }
                    Some(mx) => {
                        let mut splits = Vec::new();
                        for _ in *min..*mx {
                            let s = self.emit(Inst::Split(0, 0))?;
                            splits.push(s);
                            self.c(ast)?;
                        }
                        let exit = self.prog.len();
                        for s in splits {
                            if *greedy {
                                self.prog[s] = Inst::Split(s + 1, exit);
                            } else {
                                self.prog[s] = Inst::Split(exit, s + 1);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Character positions of a match: `[whole, group1, ...]`, None for unmatched groups.
pub type Captures = Vec<Option<(usize, usize)>>;

enum Bt {
    Pc(usize, usize),
    Restore(usize, usize),
}

impl Regex {
    pub fn new(pattern: &str, mut flags: Flags) -> Result<Regex, TclError> {
        let mut pat = pattern;
        if let Some(rest) = pat.strip_prefix("***=") {
            flags.quote = true;
            pat = rest;
        } else if let Some(rest) = pat.strip_prefix("***:") {
            pat = rest;
        }
        // embedded options
        if !flags.quote {
            if let Some(rest) = pat.strip_prefix("(?") {
                if let Some(end) = rest.find(')') {
                    let opts = &rest[..end];
                    if !opts.is_empty() && opts.chars().all(|c| "bceimnpqstwx".contains(c)) {
                        for c in opts.chars() {
                            match c {
                                'i' => flags.nocase = true,
                                'c' => flags.nocase = false,
                                'n' | 'm' => {
                                    flags.linestop = true;
                                    flags.lineanchor = true
                                }
                                'p' => flags.linestop = true,
                                'w' => flags.lineanchor = true,
                                's' => {
                                    flags.linestop = false;
                                    flags.lineanchor = false
                                }
                                'x' => flags.expanded = true,
                                't' => flags.expanded = false,
                                'q' => flags.quote = true,
                                _ => {}
                            }
                        }
                        pat = &rest[end + 1..];
                    }
                }
            }
        }
        let mut classes = Vec::new();
        let (ast, ngroups, has_alt) = if flags.quote {
            (Ast::Concat(pat.chars().map(Ast::Char).collect()), 0, false)
        } else {
            let mut p = Parser {
                p: pat.chars().collect(),
                i: 0,
                flags,
                ngroups: 0,
                classes: Vec::new(),
                depth: 0,
                has_alt: false,
                backrefs: Vec::new(),
            };
            let ast = p.alt()?;
            if p.i < p.p.len() {
                return Err(cerr("parentheses () not balanced"));
            }
            classes = std::mem::take(&mut p.classes);
            (ast, p.ngroups, p.has_alt)
        };
        let pref = preference(&ast).unwrap_or(true);
        let exhaustive = has_alt || (!pref && has_greedy(&ast));
        let anchored = !flags.lineanchor && starts_anchored(&ast);
        let mut c = Compiler {
            prog: Vec::new(),
            nslots: 2 * (ngroups + 1),
        };
        c.emit(Inst::Save(0))?;
        c.c(&ast)?;
        c.emit(Inst::Save(1))?;
        c.emit(Inst::Match)?;
        Ok(Regex {
            prog: c.prog,
            classes,
            ngroups,
            nslots: c.nslots,
            flags,
            exhaustive,
            prefer_short: !pref,
            anchored,
        })
    }

    fn eq(&self, a: char, b: char) -> bool {
        a == b
            || (self.flags.nocase && {
                let la = a.to_lowercase().next().unwrap_or(a);
                let lb = b.to_lowercase().next().unwrap_or(b);
                la == lb
            })
    }

    fn is_word(c: Option<&char>) -> bool {
        c.is_some_and(|&c| c.is_alphanumeric() || c == '_')
    }

    /// Run the program from `pc` at `pos`. Returns the end position of the match (and
    /// leaves captures in `slots`).
    fn run(
        &self,
        text: &[char],
        pc0: usize,
        pos0: usize,
        slots: &mut Vec<usize>,
        steps: &mut u64,
        exhaustive: bool,
        depth: usize,
        base: usize,
    ) -> Result<Option<usize>, TclError> {
        let mut stack: Vec<Bt> = vec![Bt::Pc(pc0, pos0)];
        let mut best: Option<(usize, Vec<usize>)> = None;
        let none = usize::MAX;
        while let Some(b) = stack.pop() {
            let (mut pc, mut pos) = match b {
                Bt::Restore(s, v) => {
                    if let Some(x) = slots.get_mut(s) {
                        *x = v;
                    }
                    continue;
                }
                Bt::Pc(pc, pos) => (pc, pos),
            };
            loop {
                *steps += 1;
                if *steps > MAX_STEPS {
                    return Err(TclError::with_code(
                        "regular expression too complex to match (backtracking limit)",
                        "REGEXP LIMIT",
                    ));
                }
                let Some(inst) = self.prog.get(pc) else { break };
                match inst {
                    Inst::Char(c) => match text.get(pos) {
                        Some(&t) if self.eq(t, *c) => {
                            pc += 1;
                            pos += 1;
                        }
                        _ => break,
                    },
                    Inst::Any => match text.get(pos) {
                        Some(&t) if !(self.flags.linestop && t == '\n') => {
                            pc += 1;
                            pos += 1;
                        }
                        _ => break,
                    },
                    Inst::Class(i) => match (text.get(pos), self.classes.get(*i)) {
                        (Some(&t), Some(cl)) if cl.matches(t, self.flags.nocase) => {
                            pc += 1;
                            pos += 1;
                        }
                        _ => break,
                    },
                    Inst::Split(a, b) => {
                        stack.push(Bt::Pc(*b, pos));
                        pc = *a;
                    }
                    Inst::Jmp(a) => pc = *a,
                    Inst::Save(s) => {
                        let old = slots.get(*s).copied().unwrap_or(none);
                        stack.push(Bt::Restore(*s, old));
                        if let Some(x) = slots.get_mut(*s) {
                            *x = pos;
                        }
                        pc += 1;
                    }
                    Inst::Check(s) => {
                        if slots.get(*s).copied() == Some(pos) {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Assert(k) => {
                        let prev = if pos > 0 { text.get(pos - 1) } else { None };
                        let next = text.get(pos);
                        let ok = match k {
                            Assert::Bol => {
                                pos == 0 || (self.flags.lineanchor && prev == Some(&'\n'))
                            }
                            Assert::Eol => {
                                pos == text.len() || (self.flags.lineanchor && next == Some(&'\n'))
                            }
                            Assert::StrStart => pos == base,
                            Assert::StrEnd => pos == text.len(),
                            Assert::WordB => Self::is_word(prev) != Self::is_word(next),
                            Assert::NotWordB => Self::is_word(prev) == Self::is_word(next),
                            Assert::WordStart => !Self::is_word(prev) && Self::is_word(next),
                            Assert::WordEnd => Self::is_word(prev) && !Self::is_word(next),
                        };
                        if !ok {
                            break;
                        }
                        pc += 1;
                    }
                    Inst::Backref(n) => {
                        let (s, e) = (
                            slots.get(2 * n).copied().unwrap_or(none),
                            slots.get(2 * n + 1).copied().unwrap_or(none),
                        );
                        if s == none || e == none || e < s {
                            break;
                        }
                        let len = e - s;
                        if pos + len > text.len() {
                            break;
                        }
                        let ok = (0..len).all(|k| match (text.get(s + k), text.get(pos + k)) {
                            (Some(&a), Some(&b)) => self.eq(a, b),
                            _ => false,
                        });
                        if !ok {
                            break;
                        }
                        pos += len;
                        pc += 1;
                    }
                    Inst::Look { neg, next } => {
                        if depth > 50 {
                            return Err(cerr("lookahead nesting too deep"));
                        }
                        let mut sub = slots.clone();
                        let m =
                            self.run(text, pc + 1, pos, &mut sub, steps, false, depth + 1, base)?;
                        if m.is_some() == *neg {
                            break;
                        }
                        pc = *next;
                    }
                    Inst::Match => {
                        if !exhaustive {
                            return Ok(Some(pos));
                        }
                        let better = match &best {
                            None => true,
                            Some((bp, bs)) => {
                                if pos == *bp {
                                    self.groups_better(slots, bs)
                                } else if self.prefer_short {
                                    pos < *bp
                                } else {
                                    pos > *bp
                                }
                            }
                        };
                        if better {
                            best = Some((pos, slots.clone()));
                            if !self.prefer_short && pos == text.len() && self.ngroups == 0 {
                                stack.clear();
                            }
                        }
                        break;
                    }
                }
            }
        }
        if let Some((p, s)) = best {
            *slots = s;
            return Ok(Some(p));
        }
        Ok(None)
    }

    /// POSIX-style tie break between two matches of equal extent: the earlier group
    /// that starts earlier, or starts at the same place and is longer, wins.
    fn groups_better(&self, a: &[usize], b: &[usize]) -> bool {
        let none = usize::MAX;
        for g in 1..=self.ngroups {
            let (as_, ae) = (
                a.get(2 * g).copied().unwrap_or(none),
                a.get(2 * g + 1).copied().unwrap_or(none),
            );
            let (bs, be) = (
                b.get(2 * g).copied().unwrap_or(none),
                b.get(2 * g + 1).copied().unwrap_or(none),
            );
            if (as_, ae) == (bs, be) {
                continue;
            }
            if as_ == none || ae == none {
                return false;
            }
            if bs == none || be == none {
                return true;
            }
            if as_ != bs {
                return as_ < bs;
            }
            return ae > be;
        }
        false
    }

    /// Find the first match starting at or after `start` (a char index).
    pub fn find_at(&self, text: &[char], start: usize) -> Result<Option<Captures>, TclError> {
        let mut steps = 0u64;
        let mut slots = vec![usize::MAX; self.nslots];
        let last = if self.anchored {
            start.min(text.len())
        } else {
            text.len()
        };
        let mut s = start;
        while s <= last {
            for x in slots.iter_mut() {
                *x = usize::MAX;
            }
            if self
                .run(
                    text,
                    0,
                    s,
                    &mut slots,
                    &mut steps,
                    self.exhaustive,
                    0,
                    start,
                )?
                .is_some()
            {
                let mut caps = Vec::with_capacity(self.ngroups + 1);
                for g in 0..=self.ngroups {
                    let a = slots.get(2 * g).copied().unwrap_or(usize::MAX);
                    let b = slots.get(2 * g + 1).copied().unwrap_or(usize::MAX);
                    caps.push(if a == usize::MAX || b == usize::MAX || b < a {
                        None
                    } else {
                        Some((a, b))
                    });
                }
                return Ok(Some(caps));
            }
            if self.anchored {
                break;
            }
            s += 1;
        }
        Ok(None)
    }

    pub fn is_match(&self, s: &str) -> Result<bool, TclError> {
        let t: Vec<char> = s.chars().collect();
        Ok(self.find_at(&t, 0)?.is_some())
    }
}

fn starts_anchored(a: &Ast) -> bool {
    match a {
        Ast::Assert(Assert::Bol) | Ast::Assert(Assert::StrStart) => true,
        Ast::Concat(v) => v.first().is_some_and(starts_anchored),
        Ast::Group(g, _) => starts_anchored(g),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, s: &str) -> Option<String> {
        let r = Regex::new(p, Flags::default()).ok()?;
        let t: Vec<char> = s.chars().collect();
        let c = r.find_at(&t, 0).ok()??;
        let (a, b) = c[0]?;
        Some(t[a..b].iter().collect())
    }

    #[test]
    fn basics() {
        assert_eq!(m("a+", "baaac").as_deref(), Some("aaa"));
        assert_eq!(m("a|ab", "ab").as_deref(), Some("ab"));
        assert_eq!(m("a.*?b", "axxbyyb").as_deref(), Some("axxb"));
        assert_eq!(m("(a)\\1", "xaay").as_deref(), Some("aa"));
        assert_eq!(m("^\\d{2,3}", "12345").as_deref(), Some("123"));
        assert_eq!(m("[[:alpha:]]+", "12ab3").as_deref(), Some("ab"));
        assert_eq!(m("\\mfoo\\M", "a foo b").as_deref(), Some("foo"));
        assert_eq!(m("(a*)*b", "aaab").as_deref(), Some("aaab"));
        assert_eq!(m("x(?=y)", "xzxy").as_deref(), Some("x"));
        assert_eq!(m("[^a-c]+", "abcdef").as_deref(), Some("def"));
        assert!(Regex::new("(a", Flags::default()).is_err());
        assert!(Regex::new("a**", Flags::default()).is_err());
        assert!(Regex::new("[a", Flags::default()).is_err());
    }
}
