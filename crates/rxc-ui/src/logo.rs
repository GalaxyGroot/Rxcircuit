// SPDX-License-Identifier: MIT
//! The start-up header in plain characters: the circuit of Rxcircuit's icon (inverter,
//! resistor, capacitor, ground), the name and the version. It is the first text in the
//! console; `rxcircuit` also prints it in the terminal it was started from.

use std::io::{IsTerminal, Write};

/// What a part of the header shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// wires and text
    Text,
    /// the input
    Input,
    /// the capacitor
    Capacitor,
    /// ground
    Ground,
}

/// The circuit (the input is split off its line) and what stands beside it.
const LINES: [(Ink, &str, &str); 8] = [
    (Ink::Text, r"   |\", ""),
    (
        Ink::Text,
        r"o--| >o--/\/\/--+",
        r" ____            _                _ _",
    ),
    (
        Ink::Text,
        r"   |/           |",
        r"|  _ \ __  _____(_)_ __ ___ _   _(_) |_",
    ),
    (
        Ink::Capacitor,
        r"              =====",
        r"| |_) |\ \/ / __| | '__/ __| | | | | __|",
    ),
    (
        Ink::Capacitor,
        r"              -----",
        r"|  _ <  >  < (__| | | | (__| |_| | | |_",
    ),
    (
        Ink::Text,
        r"                |",
        r"|_| \_\/_/\_\___|_|_|  \___|\__,_|_|\__|",
    ),
    (
        Ink::Ground,
        r"               ---",
        concat!("Rxcircuit ", env!("CARGO_PKG_VERSION")),
    ),
    (Ink::Ground, r"                V", ""),
];

/// Where the name begins.
const NAME_AT: usize = 26;

/// The header's lines, each in parts of one ink; `hint` stands on the last one.
pub fn lines(hint: &str) -> Vec<Vec<(Ink, String)>> {
    let last = LINES.len() - 1;
    LINES
        .iter()
        .enumerate()
        .map(|(i, (ink, circuit, beside))| {
            let beside = if i == last { hint } else { beside };
            let mut parts = Vec::new();
            let mut rest = *circuit;
            if let Some(r) = rest.strip_prefix('o') {
                parts.push((Ink::Input, "o".to_string()));
                rest = r;
            }
            parts.push((*ink, rest.to_string()));
            if !beside.is_empty() {
                let gap = NAME_AT.saturating_sub(circuit.len());
                parts.push((Ink::Text, format!("{}{beside}", " ".repeat(gap))));
            }
            parts
        })
        .collect()
}

/// The header for a terminal.
fn terminal(colour: bool) -> String {
    let mut out = String::new();
    for line in lines("") {
        for (ink, text) in line {
            let code = match ink {
                Ink::Input => "31",
                Ink::Capacitor => "94",
                Ink::Ground => "32",
                Ink::Text => "",
            };
            if colour && !code.is_empty() {
                out.push_str(&format!("\x1b[{code}m{text}\x1b[0m"));
            } else {
                out.push_str(&text);
            }
        }
        out.push('\n');
    }
    out.push('\n');
    out
}

/// Whether the terminal shows colours; `var` reads the environment. An old Windows console
/// would print the colour codes as text, so there only terminals known to have colours do.
fn colours(windows: bool, var: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name: &str| var(name).is_some_and(|v| !v.is_empty());
    if set("NO_COLOR") || var("TERM").is_some_and(|t| t == "dumb") {
        return false;
    }
    !windows || ["WT_SESSION", "TERM", "TERM_PROGRAM"].into_iter().any(set)
}

/// Print the header if Rxcircuit was started from a terminal (not into a file or a pipe).
pub fn print() {
    let mut out = std::io::stdout();
    if out.is_terminal() {
        let colour = colours(cfg!(windows), |n| std::env::var(n).ok());
        // (a terminal closed meanwhile is no reason to stop)
        let _ = out.write_all(terminal(colour).as_bytes());
        let _ = out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_stands_in_one_column() {
        for line in lines("hint") {
            let text: String = line.iter().map(|(_, t)| t.as_str()).collect();
            assert!(text.is_ascii());
            if let Some((_, beside)) = line.get(1..).and_then(|l| l.last()) {
                let at = text.len() - beside.trim_start().len();
                assert!(at == NAME_AT || at == NAME_AT + 1, "{text}");
            }
        }
        let plain = terminal(false);
        assert!(!plain.contains('\x1b'));
        assert!(plain.contains(concat!("Rxcircuit ", env!("CARGO_PKG_VERSION"), "\n")));
        assert!(terminal(true).contains("\x1b[31mo\x1b[0m--| >o"));
    }

    #[test]
    fn colours_only_where_the_terminal_has_them() {
        let with = |windows, vars: &[(&str, &str)]| {
            colours(windows, |n| {
                vars.iter()
                    .find(|(k, _)| *k == n)
                    .map(|(_, v)| v.to_string())
            })
        };
        assert!(with(false, &[("TERM", "xterm-256color")]));
        assert!(!with(false, &[("TERM", "dumb")]));
        assert!(!with(false, &[("NO_COLOR", "1")]));
        assert!(!with(true, &[]));
        assert!(with(true, &[("WT_SESSION", "x")]));
        assert!(!with(true, &[("WT_SESSION", "x"), ("NO_COLOR", "1")]));
    }
}
