# Rxcircuit

[XCircuit](http://opencircuitdesign.com/xcircuit/), the schematic capture and circuit drawing
program, rebuilt in Rust. It runs natively on macOS, Windows and Linux, with no X server,
Tcl/Tk or XQuartz.

![Rxcircuit main window](docs/screenshots/main-window.png)

## Features

- **Compatible files:** reads and writes XCircuit drawings (`.ps`) and libraries (`.lps`).
- **Netlists:** SPICE, flat SPICE, sim, flat sim and PCB.
- **Export:** PostScript, EPS, SVG, PNG and PDF.
- **Tcl scripting:** the `xcircuit::` commands, run by a built-in Tcl interpreter.
- **Familiar interface:** XCircuit's menus, toolbar and key bindings, plus a Tcl console and
  a shell window.
- **Automation:** a command-line tool and an [MCP server](crates/rxc-mcp/README.md) for
  Claude Code and other MCP clients, which can also work in the window you have open.

Rxcircuit is in early development (0.1.x). Its output is tested against reference files
produced by the original C program.

## Quick start

You need [Rust](https://rustup.rs) 1.85 or newer. On Linux, also install the
[GUI build packages](.github/workflows/ci.yml).

```sh
git clone https://github.com/GalaxyGroot/Rxcircuit.git
cd Rxcircuit

cargo run --release -- gui reference/corpus/examples/analog1.ps   # open the window
cargo run --release -- convert drawing.ps drawing.pdf             # export
cargo run --release -- netlist drawing.ps spice                   # write a netlist
cargo run --release -- run script.tcl                             # run a Tcl script
cargo run --release -- help                                       # all commands
```

In the Windows download, double-click `rxcircuit-gui.exe` to open the window;
`rxcircuit.exe` is the command-line tool.

To build a package for your system (written to `dist/`), run `packaging/package.sh`.

## Development

```sh
cargo xtask ci    # formatting, lint, tests, layering and licence checks
```

| Path | Contents |
|---|---|
| `crates/` | the program, split into layers from geometry up to the CLI and window |
| `runtime/` | XCircuit's fonts, symbol libraries and Tcl scripts |
| `reference/` | [test drawings and expected output](reference/README.md) from the C XCircuit |
| `docs/` | [Tcl compatibility](docs/tcl-compat.md) |
| `packaging/` | build scripts for release packages |

## Credits and license

XCircuit was created by R. Timothy Edwards. Rxcircuit is released under the
[MIT License](LICENSE). Bundled libraries and fonts keep their own notices.
