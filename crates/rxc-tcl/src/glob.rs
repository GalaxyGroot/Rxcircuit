// SPDX-License-Identifier: MIT
//! Glob-style matching (Tcl_StringCaseMatch).

fn fold(c: char, nocase: bool) -> char {
    if nocase {
        c.to_lowercase().next().unwrap_or(c)
    } else {
        c
    }
}

/// `string match` semantics: `*`, `?`, `[a-z]`, `\x`.
pub fn glob_match(pat: &str, s: &str, nocase: bool) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    match_from(&p, &t, nocase, 0)
}

fn match_from(p: &[char], t: &[char], nocase: bool, depth: usize) -> bool {
    let mut pi = 0;
    let mut ti = 0;
    // iterative with single backtrack point for '*' (standard wildcard algorithm)
    let mut star: Option<(usize, usize)> = None;
    loop {
        if pi < p.len() {
            match p[pi] {
                '*' => {
                    while pi < p.len() && p[pi] == '*' {
                        pi += 1;
                    }
                    if pi == p.len() {
                        return true;
                    }
                    star = Some((pi, ti));
                    continue;
                }
                '?' => {
                    if ti < t.len() {
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                }
                '[' => {
                    if ti < t.len() {
                        if let Some((ok, np)) = class_match(p, pi, t[ti], nocase) {
                            if ok {
                                pi = np;
                                ti += 1;
                                continue;
                            }
                        } else {
                            return false;
                        }
                    }
                }
                '\\' => {
                    let (c, np) = if pi + 1 < p.len() {
                        (p[pi + 1], pi + 2)
                    } else {
                        ('\\', pi + 1)
                    };
                    if ti < t.len() && fold(c, nocase) == fold(t[ti], nocase) {
                        pi = np;
                        ti += 1;
                        continue;
                    }
                }
                c => {
                    if ti < t.len() && fold(c, nocase) == fold(t[ti], nocase) {
                        pi += 1;
                        ti += 1;
                        continue;
                    }
                }
            }
        } else if ti == t.len() {
            return true;
        }
        // mismatch: backtrack to last star
        match star {
            Some((sp, st)) if st < t.len() => {
                star = Some((sp, st + 1));
                pi = sp;
                ti = st + 1;
            }
            _ => return false,
        }
        let _ = depth;
    }
}

/// Match `c` against the bracket expression at `p[pi] == '['`.
/// Returns (matched, index after `]`), or None if unterminated (Tcl: no match).
fn class_match(p: &[char], pi: usize, c: char, nocase: bool) -> Option<(bool, usize)> {
    let mut i = pi + 1;
    let ch = fold(c, nocase);
    let mut matched = false;
    loop {
        if i >= p.len() {
            return None;
        }
        if p[i] == ']' {
            return Some((matched, i + 1));
        }
        let mut start = p[i];
        if start == '\\' {
            i += 1;
            start = *p.get(i)?;
        }
        i += 1;
        if i + 1 < p.len() && p[i] == '-' && p[i + 1] != ']' {
            let mut end = p[i + 1];
            i += 2;
            if end == '\\' {
                end = *p.get(i)?;
                i += 1;
            }
            let (a, b) = (fold(start, nocase), fold(end, nocase));
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            if ch >= lo && ch <= hi {
                matched = true;
            }
        } else if fold(start, nocase) == ch {
            matched = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::glob_match;
    #[test]
    fn basics() {
        assert!(glob_match("a*c", "abbbc", false));
        assert!(glob_match("*", "", false));
        assert!(!glob_match("a?c", "ac", false));
        assert!(glob_match("[a-c]x", "bx", false));
        assert!(glob_match("A*", "abc", true));
        assert!(glob_match("a\\*", "a*", false));
        assert!(!glob_match("a\\*", "ab", false));
        assert!(glob_match("*.tcl", "x.tcl", false));
    }
}
