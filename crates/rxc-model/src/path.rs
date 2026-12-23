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

#[cfg(test)]
mod tests {
    use super::*;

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
