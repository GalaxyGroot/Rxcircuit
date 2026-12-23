// SPDX-License-Identifier: MIT
//! Deterministic fuzzing: garbled scripts must never panic or hang.

use rxc_tcl::Interp;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[(self.next() as usize) % v.len()]
    }
}

const VOCAB: &[&str] = &[
    "set",
    "x",
    "y",
    "$x",
    "${y}",
    "$a(",
    "$a(x)",
    "[",
    "]",
    "{",
    "}",
    "\"",
    "\\",
    ";",
    "\n",
    " ",
    " ",
    " ",
    "#",
    "{*}",
    "expr",
    "1",
    "0",
    "-1",
    "2.5",
    "1e308",
    "0x7fffffffffffffff",
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "<<",
    "(",
    ")",
    "?",
    ":",
    "&&",
    "||",
    "eq",
    "in",
    "list",
    "lindex",
    "lrange",
    "end",
    "end-1",
    "lsort",
    "lsearch",
    "-all",
    "-inline",
    "string",
    "map",
    "range",
    "repeat",
    "is",
    "integer",
    "regexp",
    "regsub",
    "(a|b)*",
    "\\1",
    "[a-",
    "{2,3}",
    ".*?",
    "^",
    "$",
    "format",
    "%d",
    "%s",
    "%*d",
    "%1$s",
    "scan",
    "dict",
    "create",
    "get",
    "for",
    "proc",
    "p",
    "args",
    "return",
    "-code",
    "-level",
    "catch",
    "try",
    "on",
    "error",
    "finally",
    "uplevel",
    "#0",
    "upvar",
    "global",
    "namespace",
    "eval",
    "ns",
    "::",
    "variable",
    "info",
    "level",
    "commands",
    "foreach",
    "while",
    "if",
    "else",
    "switch",
    "-glob",
    "default",
    "break",
    "continue",
    "incr",
    "append",
    "lappend",
    "array",
    "names",
    "subst",
    "split",
    "join",
    "concat",
    "apply",
    "trace",
    "add",
    "write",
    "rename",
    "unknown",
    "interp",
    "alias",
    "{}",
    "lset",
    "lreplace",
    "linsert",
    "lmap",
    "string",
    "trim",
    "toupper",
    "first",
    "é",
    "\\u00e9",
    "\\x41",
    "\\777",
];

fn sandbox() -> Interp {
    let mut it = Interp::new();
    it.set_output(Box::new(|_, _| {}));
    it.set_step_limit(Some(20_000));
    // no file system, no sleeping, no exiting
    let r = it.eval(
        "foreach c {file open close source glob cd pwd exec after vwait update exit socket gets read puts chan fconfigure} { rename $c {} }",
    );
    assert!(r.is_ok(), "{r:?}");
    it
}

#[test]
fn fuzz_token_soup() {
    let mut rng = Lcg(0x5eed);
    let mut it = sandbox();
    for round in 0..3000 {
        let n = 1 + rng.next() % 40;
        let mut s = String::new();
        for _ in 0..n {
            s.push_str(rng.pick(VOCAB));
            if rng.next() % 3 == 0 {
                s.push(' ');
            }
        }
        let _ = it.eval(&s);
        if round % 200 == 0 {
            it = sandbox();
        }
    }
}

#[test]
fn fuzz_random_bytes() {
    let mut rng = Lcg(42);
    let mut it = sandbox();
    let alphabet = b"{}[]$\\\";# \n\tabcxyz0123()*+-?:.^|,%";
    for _ in 0..3000 {
        let n = (rng.next() % 64) as usize;
        let bytes: Vec<u8> = (0..n)
            .map(|_| {
                let r = rng.next();
                if r % 4 == 0 {
                    (r >> 8) as u8
                } else {
                    alphabet[(r as usize >> 3) % alphabet.len()]
                }
            })
            .collect();
        let s = String::from_utf8_lossy(&bytes).into_owned();
        let _ = it.eval(&s);
        let _ = it.eval(&format!("expr {{{s}}}"));
        let _ = it.eval(&format!("regexp {{{s}}} abcaab"));
        let _ = it.eval(&format!("format {{{s}}} 1 2 3"));
        let _ = it.eval(&format!("scan {{a1 b2}} {{{s}}}"));
        let _ = it.eval(&format!("llength {{{s}}}"));
        let _ = rxc_tcl::parse_list(&s);
    }
}

#[test]
fn fuzz_regex_patterns() {
    let mut rng = Lcg(7);
    let mut it = sandbox();
    let parts = [
        "a",
        "b",
        ".",
        "*",
        "+",
        "?",
        "*?",
        "|",
        "(",
        ")",
        "(?:",
        "[ab]",
        "[^a]",
        "\\d",
        "\\w",
        "\\1",
        "{1,3}",
        "^",
        "$",
        "\\m",
        "\\y",
        "(?=a)",
        "(?!b)",
        "[[:alpha:]]",
        "x{0,}",
        "\\",
        "[",
        "]",
        "{",
    ];
    for _ in 0..2000 {
        let n = 1 + rng.next() % 12;
        let p: String = (0..n).map(|_| rng.pick(&parts)).collect();
        let _ = it.eval(&format!(
            "regexp -all -inline -- {{{p}}} {{aabbab ab_1 xa}}"
        ));
        let _ = it.eval(&format!("regsub -all -- {{{p}}} {{aabbab ab}} {{<&\\1>}}"));
    }
}

#[test]
fn fuzz_mutated_corpus() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut scripts: Vec<Vec<u8>> = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        for case in text.split("\n### ").skip(1) {
            let body = case.split("\n>>>\n").next().unwrap_or("");
            let script = body.split_once('\n').map(|x| x.1).unwrap_or("");
            // skip cases that touch files or wait on timers
            if !script.contains("file") && !script.contains("open") && !script.contains("after") {
                scripts.push(script.as_bytes().to_vec());
            }
        }
    }
    let mut rng = Lcg(99);
    let mut it = sandbox();
    let junk = b"{}[]$\\\"; \n#()";
    for round in 0..4000 {
        if scripts.is_empty() {
            break;
        }
        let mut s = scripts[(rng.next() as usize) % scripts.len()].clone();
        for _ in 0..(1 + rng.next() % 4) {
            if s.is_empty() {
                break;
            }
            let pos = (rng.next() as usize) % s.len();
            match rng.next() % 3 {
                0 => {
                    s.remove(pos);
                }
                1 => s.insert(pos, junk[(rng.next() as usize) % junk.len()]),
                _ => s[pos] = junk[(rng.next() as usize) % junk.len()],
            }
        }
        let _ = it.eval(&String::from_utf8_lossy(&s));
        if round % 100 == 0 {
            it = sandbox();
        }
    }
}
