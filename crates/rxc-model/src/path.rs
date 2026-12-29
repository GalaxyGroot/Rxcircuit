// SPDX-License-Identifier: MIT
//! File names inside path strings, by the rules of the system the program is built for:
//! `/` separates everywhere, `\` only on Windows (elsewhere it is part of a file name).
//! Circuit hierarchy names are not file paths and always use `/`.

/// Byte index of the last path separator.
pub fn rfind_sep(p: &str) -> Option<usize> {
    if cfg!(windows) {
        p.rfind(['/', '\\'])
    } else {
        p.rfind('/')
    }
}

/// `(directory, file name)`; the directory is `.` when `p` has no separator.
pub fn split_dir(p: &str) -> (&str, &str) {
    match rfind_sep(p) {
        Some(k) => (&p[..k], &p[k + 1..]),
        None => (".", p),
    }
}

/// The part after the last separator.
pub fn basename(p: &str) -> &str {
    split_dir(p).1
}

/// A command the user typed, with the paths in it as Tcl reads them. In Tcl a `\` starts a
/// special character (`\t` is a tab), so `D:\tools\inv.ps` would be garbled. On macOS and
/// Linux, where `\` can be part of a name, nothing is changed. Not for scripts: they say
/// what they mean.
pub fn typed(command: &str) -> String {
    if cfg!(windows) {
        slashes(command)
    } else {
        command.to_string()
    }
}

/// Write each path that starts with a drive (`D:\lib\inv`, also `D:\\lib\\inv`) with `/`.
/// In quotes or braces it ends with them, so it can have spaces: `"D:\my cells\inv"`.
fn slashes(command: &str) -> String {
    let c: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut i = 0;
    while i < c.len() {
        let before = i.checked_sub(1).map(|k| c[k]);
        let starts = before.is_none_or(|b| b.is_whitespace() || "\"{[;+=".contains(b));
        let drive = c[i].is_ascii_alphabetic() && c[i + 1..].starts_with(&[':', '\\']);
        if !(starts && drive) {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let quote = before.filter(|b| "\"{".contains(*b));
        let ends = |x: char| match quote {
            Some('{') => x == '}',
            Some(_) => x == '"',
            None => x.is_whitespace() || "\"}];".contains(x),
        };
        while i < c.len() && !ends(c[i]) {
            if c[i] != '\\' {
                out.push(c[i]);
                i += 1;
            } else if quote.is_none() && c.get(i + 1).is_some_and(|x| x.is_whitespace()) {
                // `\ ` is a space in the name
                out.extend([c[i], c[i + 1]]);
                i += 2;
            } else {
                out.push('/');
                i += if c.get(i + 1) == Some(&'\\') { 2 } else { 1 };
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_get_slashes() {
        for (typed, read) in [
            (
                r"page load D:\tools\front\inv.ps",
                "page load D:/tools/front/inv.ps",
            ),
            (r"load D:\\tools\\inv.mag", "load D:/tools/inv.mag"),
            (r"load D:/tools/inv", "load D:/tools/inv"),
            (r#"load "D:\my cells\inv""#, r#"load "D:/my cells/inv""#),
            (
                r"load {D:\my cells\inv}; box",
                "load {D:/my cells/inv}; box",
            ),
            (r"load D:\my\ cells\inv", r"load D:/my\ cells/inv"),
            (r"cd d:\lib\", "cd d:/lib/"),
            (
                r"lappend XCIRCUIT_LIB_DIR D:\lib",
                "lappend XCIRCUIT_LIB_DIR D:/lib",
            ),
            (
                r"foreach f [glob C:\a\*.ps] {puts $f\n}",
                r"foreach f [glob C:/a/*.ps] {puts $f\n}",
            ),
            (r"C:\x", "C:/x"),
        ] {
            assert_eq!(slashes(typed), read);
        }
    }

    #[test]
    fn everything_else_stays() {
        for s in [
            r#"puts "a\tb\n""#,
            r"regexp {\d+:\s} $x",
            r"set s abC:\n",
            r"label a\[1\]",
            "box 0 0 1 1",
            "é: \\ü",
            "",
        ] {
            assert_eq!(slashes(s), s);
        }
    }

    #[test]
    fn typed_paths_change_only_on_windows() {
        let read = if cfg!(windows) {
            "source D:/a.tcl"
        } else {
            r"source D:\a.tcl"
        };
        assert_eq!(typed(r"source D:\a.tcl"), read);
    }

    #[test]
    fn forward_slash_separates_on_every_system() {
        assert_eq!(basename("/a/b/c.ps"), "c.ps");
        assert_eq!(split_dir("a/b/c.ps"), ("a/b", "c.ps"));
        assert_eq!(split_dir("c.ps"), (".", "c.ps"));
        assert_eq!(basename("a/"), "");
    }

    #[cfg(windows)]
    #[test]
    fn backslash_separates_on_windows() {
        assert_eq!(basename(r"D:\a\b\c.ps"), "c.ps");
        assert_eq!(basename(r"D:\a/b\c.ps"), "c.ps");
        assert_eq!(split_dir(r"a\b/c.ps"), (r"a\b", "c.ps"));
    }

    #[cfg(not(windows))]
    #[test]
    fn backslash_is_part_of_a_name_elsewhere() {
        assert_eq!(basename(r"a/b\c.ps"), r"b\c.ps");
    }
}
