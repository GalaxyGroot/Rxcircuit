// SPDX-License-Identifier: MIT
//! Help pages of the command line: the overview and one page per command, both made from
//! [`COMMANDS`]. Pages fit 80 columns.

use std::fmt::Write as _;

const WEBSITE: &str = "https://github.com/GalaxyGroot/Rxcircuit";

/// One command's help.
pub struct Command {
    pub name: &'static str,
    /// Heading it is listed under in the overview.
    group: &'static str,
    /// What it does, in one line.
    summary: &'static str,
    /// What follows `rxcircuit <name>`.
    args: &'static str,
    /// Details, one output line per line (may be empty).
    details: &'static str,
    /// Arguments and options: (name, meaning).
    options: &'static [(&'static str, &'static str)],
    /// Command lines to copy.
    examples: &'static [&'static str],
}

const PAGE: (&str, &str) = ("--page N", "page to use, from 1 (default: the file's page)");

/// The commands, in the order the overview lists them.
pub const COMMANDS: &[Command] = &[
    Command {
        name: "gui",
        group: "Window",
        summary: "open the window (also: rxcircuit <file>)",
        args: "[file] [options]",
        details: "",
        options: &[
            (
                "--screenshot <png>",
                "save the window after a few frames and quit",
            ),
            ("--size WxH", "window size, 100 to 10000 each way"),
            ("--eval <tcl>", "run Tcl in the window's console at startup"),
            (
                "--mcp-serve [port]",
                "start the window's MCP server (see help mcp)",
            ),
        ],
        examples: &["rxcircuit gui amp.ps", "rxcircuit amp.ps"],
    },
    Command {
        name: "info",
        group: "Drawings",
        summary: "show the page facts of a drawing",
        args: "<file.ps>",
        details: "",
        options: &[],
        examples: &["rxcircuit info amp.ps"],
    },
    Command {
        name: "save",
        group: "Drawings",
        summary: "load a drawing and save it again",
        args: "<in.ps> <out.ps>",
        details: "",
        options: &[],
        examples: &["rxcircuit save old.ps new.ps"],
    },
    Command {
        name: "netlist",
        group: "Drawings",
        summary: "write a netlist of a schematic",
        args: "<in.ps> <format> [out] [--page N]",
        details: "Formats: spice, flatspice, sim, flatsim, pcb, or all.\n\
                  out `-` is standard output; the default is <schematic>.<ext>.\n\
                  With `all`, out is a directory (default: the current one).",
        options: &[PAGE],
        examples: &[
            "rxcircuit netlist amp.ps spice -",
            "rxcircuit netlist amp.ps all netlists",
        ],
    },
    Command {
        name: "number",
        group: "Schematic",
        summary: "number the components (M1, M2, R1), or check the numbers",
        args: "<drawing.ps> [options]",
        details: "Gives a number to every component that still shows \"?\" and saves the\n\
                  drawing. Parts are taken from top to bottom, then left to right. With\n\
                  --renumber all of them start again from 1 (names such as Mbias stay): the\n\
                  names in the netlist change too. --check changes nothing and fails if a\n\
                  number is missing or used twice.",
        options: &[
            ("--renumber", "number all components again"),
            (
                "--check",
                "only report; exit status 1 if something is wrong",
            ),
            ("-o FILE", "save to FILE instead of the drawing itself"),
            ("--page N", "only this page, from 1 (default: every page)"),
        ],
        examples: &[
            "rxcircuit number amp.ps --check",
            "rxcircuit number amp.ps --renumber -o amp2.ps",
        ],
    },
    Command {
        name: "simulate",
        group: "Simulation",
        summary: "simulate a schematic with ngspice (through rSVsim)",
        args: "<drawing.ps> [test.cir] [options]",
        details: "Writes the drawing's netlist and runs it. Alone, the drawing holds its\n\
                  sources and analysis as info labels: spice1:, spice2:, ... go before the\n\
                  devices, spice-1:, spice-2:, ... after (spice-1:.tran 1n 1u). A test circuit\n\
                  loads the netlist, written beside it, with .include <drawing>.spc.\n\
                  rSVsim is found by the line `simulator <path>` in .rxcircuitrc, the\n\
                  variable RSVSIM, or PATH. It runs ngspice, here or in Docker:\n\
                  see `rsvsim help spice`.",
        options: &[
            PAGE,
            ("--vision", "open the waveforms afterwards"),
            (
                "--backend docker",
                "and the other options of `rsvsim spice`",
            ),
        ],
        examples: &[
            "rxcircuit simulate inverter.ps --vision",
            "rxcircuit simulate amp.ps amp_tb.cir --plot \"v(out)\" -o out.png",
        ],
    },
    Command {
        name: "convert",
        group: "Export",
        summary: "export by the output extension (.ps .eps .svg .png .pdf)",
        args: "<in.ps> <out> [options]",
        details: "A PDF holds all pages unless --page is given.",
        options: &[
            PAGE,
            ("--size WxH", "PNG size in pixels"),
            ("--dpi D", "PNG resolution (default 100)"),
            ("--full", "SVG at 100% size"),
        ],
        examples: &[
            "rxcircuit convert amp.ps amp.pdf",
            "rxcircuit convert amp.ps amp.png --dpi 300",
        ],
    },
    Command {
        name: "svg",
        group: "Export",
        summary: "write one page as SVG",
        args: "<in.ps> <out.svg> [page] [--full]",
        details: "",
        options: &[PAGE, ("--full", "SVG at 100% size")],
        examples: &["rxcircuit svg amp.ps amp.svg 2"],
    },
    Command {
        name: "png",
        group: "Export",
        summary: "write one page as a raster image",
        args: "<in.ps> <out.png> [options]",
        details: "",
        options: &[
            PAGE,
            ("--size WxH", "image size in pixels"),
            ("--dpi D", "resolution (default 100)"),
        ],
        examples: &["rxcircuit png amp.ps amp.png --size 1200x900"],
    },
    Command {
        name: "pdf",
        group: "Export",
        summary: "write pages as PDF (default: all)",
        args: "<in.ps> <out.pdf> [page ...]",
        details: "",
        options: &[],
        examples: &["rxcircuit pdf amp.ps amp.pdf 1 3"],
    },
    Command {
        name: "run",
        group: "Scripting",
        summary: "run a Tcl script with the xcircuit:: commands",
        args: "<script.tcl> [args ...]",
        details: "::argv and ::argc hold the arguments; `exit N` sets the exit status.\n\
                  --help after the script name is passed to the script.",
        options: &[],
        examples: &["rxcircuit run export.tcl amp.ps"],
    },
    Command {
        name: "eval",
        group: "Scripting",
        summary: "evaluate Tcl and print the result",
        args: "<tcl>",
        details: "",
        options: &[],
        examples: &["rxcircuit eval \"xcircuit::page filename\""],
    },
    Command {
        name: "mcp",
        group: "Scripting",
        summary: "serve MCP on standard input and output",
        args: "[--attach [server]]",
        details: "Started by an MCP client such as Claude Code, not by hand.\n\
                  Alone it has a drawing of its own, without a window. --attach connects\n\
                  to the drawing in an open window; start the server there first, with\n\
                  File > Rxcircuit MCP Server or `rxcircuit gui --mcp-serve`.",
        options: &[(
            "--attach [server]",
            "an open window: the newest, or rxcircuit-<process id>",
        )],
        examples: &[
            "claude mcp add rxcircuit -- rxcircuit mcp",
            "claude mcp add rxcircuit-window -- rxcircuit mcp --attach",
        ],
    },
    Command {
        name: "reference",
        group: "Development",
        summary: "write the output tree compared with XCircuit's",
        args: "<corpus-dir> <out-dir>",
        details: "Compare the result with reference/tools/refcheck.py.",
        options: &[],
        examples: &["rxcircuit reference reference/corpus out"],
    },
    Command {
        name: "help",
        group: "Other",
        summary: "show help, or the help of one command",
        args: "[command]",
        details: "Also: rxcircuit <command> --help, or -h.",
        options: &[],
        examples: &["rxcircuit help netlist"],
    },
    Command {
        name: "version",
        group: "Other",
        summary: "print the version (also: --version, -V)",
        args: "",
        details: "",
        options: &[],
        examples: &["rxcircuit --version"],
    },
];

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// The page of `rxcircuit help`.
pub fn overview() -> String {
    let mut s = format!(
        "rxcircuit {} - view, convert and netlist XCircuit drawings\n\n\
         usage: rxcircuit <command> [arguments]\n\n\
         Examples:\n\
         \x20 rxcircuit gui amp.ps\n\
         \x20 rxcircuit convert amp.ps amp.pdf\n\
         \x20 rxcircuit netlist amp.ps spice -\n\
         \x20 rxcircuit simulate amp.ps --vision\n",
        env!("CARGO_PKG_VERSION")
    );
    let mut group = "";
    for c in COMMANDS {
        if c.group != group {
            group = c.group;
            let _ = write!(s, "\n{group}:\n");
        }
        let _ = writeln!(s, "  {:<10} {}", c.name, c.summary);
    }
    let _ = write!(
        s,
        "\nEnvironment:\n\
         \x20 XCIRCUIT_LIB_DIR  directory of XCircuit's libraries and fonts\n\
         \x20 RSVSIM            the rsvsim program (simulate)\n\n\
         Exit status: 0 success, 1 failure, 2 usage error (run, eval: the script's).\n\n\
         Run `rxcircuit help <command>` for a command's arguments and examples.\n\
         More: {WEBSITE}\n"
    );
    s
}

/// The page of `rxcircuit help <command>`.
pub fn page(c: &Command) -> String {
    let mut s = format!(
        "rxcircuit {} - {}\n\nusage: {}\n",
        c.name,
        c.summary,
        usage_line(c)
    );
    if !c.details.is_empty() {
        let _ = write!(s, "\n{}\n", c.details);
    }
    if !c.options.is_empty() {
        s.push_str("\nOptions:\n");
        for (name, meaning) in c.options {
            let _ = writeln!(s, "  {name:<20} {meaning}");
        }
    }
    s.push_str("\nExamples:\n");
    for e in c.examples {
        let _ = writeln!(s, "  {e}");
    }
    s
}

pub fn usage_line(c: &Command) -> String {
    format!("rxcircuit {} {}", c.name, c.args)
        .trim_end()
        .to_string()
}

/// Whether `args` (the command first) ask for the command's help. `run` and `eval` pass
/// later arguments to the script, and `gui --eval` takes the argument after it.
pub fn wanted(args: &[String]) -> bool {
    let flag = |a: &String| a == "--help" || a == "-h";
    match args.first().map(String::as_str) {
        Some("run" | "eval") => args.get(1).is_some_and(flag),
        Some(_) => args
            .iter()
            .enumerate()
            .skip(1)
            .any(|(i, a)| flag(a) && args.get(i - 1).map(String::as_str) != Some("--eval")),
        None => false,
    }
}

/// What to say about a first argument that is no command and no file.
pub fn unknown(word: &str) -> String {
    let looks_like_file = word.contains(['/', '\\'])
        || [".ps", ".eps"]
            .iter()
            .any(|e| word.to_ascii_lowercase().ends_with(e));
    if looks_like_file {
        return format!("rxcircuit: no such file \"{word}\"\n");
    }
    let mut s = format!("rxcircuit: unknown command \"{word}\"\n");
    let close = COMMANDS
        .iter()
        .map(|c| (distance(word, c.name), c.name))
        .min()
        .filter(|&(d, name)| d <= 2 && d < name.len());
    if let Some((_, name)) = close {
        let _ = writeln!(s, "Did you mean \"{name}\"?");
    }
    s.push_str("Run `rxcircuit help` for the list of commands.\n");
    s
}

/// Edit distance (insert, delete, replace).
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut next = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            let replace = row.get(j).map_or(usize::MAX, |d| d + usize::from(x != *y));
            let delete = row.get(j + 1).map_or(usize::MAX, |d| d + 1);
            let insert = next.get(j).map_or(usize::MAX, |d| d + 1);
            next.push(replace.min(delete).min(insert));
        }
        row = next;
    }
    row.last().copied().unwrap_or(0)
}
